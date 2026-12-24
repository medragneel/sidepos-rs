use crate::model::{CheckoutRequest, SaleReceipt};
use crate::{Database, Error, Result};
use rusqlite::{params, TransactionBehavior};

impl Database {
    /// Atomic checkout: sale, items, payments, stock movements and stock deduction
    /// are committed together or not at all. Retrying with the same idempotency key
    /// returns the original receipt instead of creating a duplicate sale.
    pub fn checkout(&mut self, req: CheckoutRequest) -> Result<SaleReceipt> {
        self.checkout_inner(req, None)
    }

    /// Like `checkout`, but `credit` of the total is put on the customer's account instead of being
    /// paid now. Whatever is paid now (`req.payments`, may be empty) plus `credit` must equal the
    /// total exactly, and the customer's credit limit must not be exceeded.
    pub fn checkout_on_credit(&mut self, req: CheckoutRequest, customer_id: i64, credit: i64) -> Result<SaleReceipt> {
        self.require(crate::users::Permission::SellOnCredit, "selling on credit")?;
        self.checkout_inner(req, Some((customer_id, credit)))
    }

    fn checkout_inner(&mut self, req: CheckoutRequest, credit: Option<(i64, i64)>) -> Result<SaleReceipt> {
        self.require(crate::users::Permission::Sell, "selling")?;
        if req.lines.is_empty() {
            return Err(Error::Invalid("cart is empty".into()));
        }
        if req.lines.iter().any(|l| l.discount > 0) {
            self.require(crate::users::Permission::Discount, "giving discounts")?;
        }
        if req.idempotency_key.trim().is_empty() {
            return Err(Error::Invalid("idempotency key required".into()));
        }

        // IMMEDIATE takes the write lock up front so stock checks can't race.
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        if let Some(existing) = tx
            .query_row(
                "SELECT id, receipt_no, total, paid, change_given FROM sales WHERE idempotency_key = ?1",
                [&req.idempotency_key],
                |r| {
                    Ok(SaleReceipt {
                        sale_id: r.get(0)?,
                        receipt_no: r.get(1)?,
                        total: r.get(2)?,
                        paid: r.get(3)?,
                        change: r.get(4)?,
                        already_existed: true,
                    })
                },
            )
            .ok()
        {
            return Ok(existing);
        }

        struct Priced {
            product_id: i64,
            name: String,
            unit_price: i64,
            unit_cost: i64,
            qty: i64,
            discount: i64,
            line_total: i64,
            tax_bp: i64,
        }
        let tax = crate::tax::settings_in(&tx);
        let mut priced = Vec::with_capacity(req.lines.len());
        let mut total = 0i64;
        for l in &req.lines {
            if l.qty <= 0 || l.discount < 0 {
                return Err(Error::Invalid("quantity must be positive and discount non-negative".into()));
            }
            let (name, price, cost, stock, own_rate): (String, i64, i64, i64, Option<i64>) = tx
                .query_row(
                    "SELECT name, price, cost, stock, tax_rate_bp FROM products WHERE id = ?1 AND active = 1",
                    [l.product_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .map_err(|_| Error::NotFound(format!("product {}", l.product_id)))?;
            // Same product on several lines: compare against what remains after earlier lines.
            let already: i64 = priced.iter().filter(|p: &&Priced| p.product_id == l.product_id).map(|p| p.qty).sum();
            if stock - already < l.qty {
                return Err(Error::InsufficientStock { name, available: stock - already, requested: l.qty });
            }
            let gross = price * l.qty;
            if l.discount > gross {
                return Err(Error::Invalid(format!("discount exceeds line total for '{name}'")));
            }
            let line_total = gross - l.discount;
            total += line_total;
            priced.push(Priced {
                product_id: l.product_id,
                name,
                unit_price: price,
                unit_cost: cost,
                qty: l.qty,
                discount: l.discount,
                line_total,
                tax_bp: if tax.enabled { own_rate.unwrap_or(tax.default_bp) } else { 0 },
            });
        }

        if req.payments.iter().any(|p| p.amount <= 0) {
            return Err(Error::Invalid("payment amounts must be positive".into()));
        }
        let paid: i64 = req.payments.iter().map(|p| p.amount).sum();
        let credit_amount = credit.map(|c| c.1).unwrap_or(0);
        let change;
        if let Some((customer_id, amount)) = credit {
            if amount <= 0 || amount > total {
                return Err(Error::Invalid("credit must be more than 0 and at most the total".into()));
            }
            if paid + amount != total {
                return Err(Error::Invalid("payments plus credit must equal the total".into()));
            }
            let (active, limit): (i64, Option<i64>) = tx
                .query_row("SELECT active, credit_limit FROM customers WHERE id = ?1", [customer_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|_| Error::NotFound(format!("customer {customer_id}")))?;
            if active == 0 {
                return Err(Error::Invalid("this customer is hidden; show the customer again first".into()));
            }
            if let Some(limit) = limit {
                let owed = crate::customers::balance_in(&tx, customer_id)?;
                if owed + amount > limit {
                    return Err(Error::Invalid(format!(
                        "credit limit exceeded: owes {owed}, limit {limit}, this sale adds {amount}"
                    )));
                }
            }
            change = 0;
        } else {
            if paid < total {
                return Err(Error::Underpaid { paid, total });
            }
            // Change can only be returned from cash.
            let cash: i64 = req.payments.iter().filter(|p| p.method == crate::model::PaymentMethod::Cash).map(|p| p.amount).sum();
            change = paid - total;
            if change > cash {
                return Err(Error::Invalid("overpayment by card cannot be refunded as change".into()));
            }
        }

        tx.execute(
            "INSERT INTO sales (receipt_no, idempotency_key, total, paid, change_given, shift_id, customer_id, credit)
             VALUES ('pending', ?1, ?2, ?3, ?4,
                     (SELECT id FROM shifts WHERE status = 'open'), ?5, ?6)",
            params![req.idempotency_key, total, paid, change, credit.map(|c| c.0), credit_amount],
        )?;
        let sale_id = tx.last_insert_rowid();
        let receipt_no = format!("R{:08}", sale_id);
        tx.execute("UPDATE sales SET receipt_no = ?1 WHERE id = ?2", params![receipt_no, sale_id])?;

        for p in &priced {
            tx.execute(
                "INSERT INTO sale_items (sale_id, product_id, name, unit_price, unit_cost, qty, discount, line_total, tax_rate_bp)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![sale_id, p.product_id, p.name, p.unit_price, p.unit_cost, p.qty, p.discount, p.line_total, p.tax_bp],
            )?;
            tx.execute("UPDATE products SET stock = stock - ?1 WHERE id = ?2", params![p.qty, p.product_id])?;
            tx.execute(
                "INSERT INTO stock_movements (product_id, delta, reason, sale_id) VALUES (?1, ?2, 'sale', ?3)",
                params![p.product_id, -p.qty, sale_id],
            )?;
        }
        for pay in &req.payments {
            tx.execute(
                "INSERT INTO payments (sale_id, method, amount) VALUES (?1, ?2, ?3)",
                params![sale_id, pay.method.as_str(), pay.amount],
            )?;
        }
        if let Some((customer_id, amount)) = credit {
            tx.execute(
                "INSERT INTO customer_ledger (customer_id, kind, amount, sale_id, shift_id)
                 VALUES (?1, 'sale', ?2, ?3, (SELECT id FROM shifts WHERE status = 'open'))",
                params![customer_id, amount, sale_id],
            )?;
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('sale_completed', ?1)",
            params![if credit_amount > 0 {
                format!("{receipt_no} total={total} credit={credit_amount} customer={}", credit.map(|c| c.0).unwrap_or(0))
            } else {
                format!("{receipt_no} total={total}")
            }],
        )?;
        tx.commit()?;

        Ok(SaleReceipt { sale_id, receipt_no, total, paid, change, already_existed: false })
    }

    /// Sum of completed sales totals (used by the dashboard).
    pub fn revenue_total(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(SUM(total),0) FROM sales WHERE status = 'completed'",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn sales_count(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT count(*) FROM sales WHERE status='completed'", [], |r| r.get(0))?)
    }
}

impl Database {
    /// Sum of all stock movements for a product (must equal `products.stock`).
    pub fn movement_sum(&self, product_id: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(SUM(delta),0) FROM stock_movements WHERE product_id = ?1",
            [product_id],
            |r| r.get(0),
        )?)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SaleSummary {
    pub id: i64,
    pub receipt_no: String,
    pub total: i64,
    pub status: String,
    /// Money already given back on this sale (partial or full).
    pub refunded: i64,
    pub created_at: String,
    /// Part of the total that was put on a customer's account.
    pub credit: i64,
    pub customer: Option<String>,
}

impl Database {
    pub fn recent_sales(&self, limit: i64) -> Result<Vec<SaleSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, receipt_no, total, status, created_at,
                    COALESCE((SELECT SUM(cash_amount + card_amount + credit_amount) FROM refunds WHERE sale_id = sales.id), 0),
                    credit, (SELECT name FROM customers WHERE id = sales.customer_id)
             FROM sales ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok(SaleSummary { id: r.get(0)?, receipt_no: r.get(1)?, total: r.get(2)?, status: r.get(3)?, created_at: r.get(4)?, refunded: r.get(5)?, credit: r.get(6)?, customer: r.get(7)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
