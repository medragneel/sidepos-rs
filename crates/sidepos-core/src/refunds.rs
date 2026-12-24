//! Refunds: whole sales or just some lines/quantities, any number of times until nothing is left.
//!
//! A sale stays `completed` while part of it is still refundable and becomes `refunded` once every
//! unit has been given back. Money goes back to the original methods: card first (never more than
//! was paid by card), the rest as cash.

use crate::shifts::RefundReceipt;
use crate::users::Permission;
use crate::{Database, Error, Result};
use rusqlite::{params, TransactionBehavior};
use std::collections::BTreeMap;

/// One line of a refund request: how many units of a sale line to take back.
#[derive(Debug, Clone, PartialEq)]
pub struct RefundLine {
    pub sale_item_id: i64,
    pub qty: i64,
}

/// A sale line together with how much of it can still be refunded.
#[derive(Debug, Clone, PartialEq)]
pub struct RefundableLine {
    pub sale_item_id: i64,
    pub name: String,
    pub qty: i64,
    pub refunded_qty: i64,
    pub line_total: i64,
    pub refunded_amount: i64,
}

impl RefundableLine {
    pub fn remaining_qty(&self) -> i64 {
        self.qty - self.refunded_qty
    }
}

/// Money for `qty` of `remaining` units left on a line: pro-rata (half up), and the final units take
/// whatever is left so the line never refunds more or less than it was sold for.
pub fn line_refund_amount(line_total: i64, orig_qty: i64, refunded_amount: i64, remaining: i64, qty: i64) -> i64 {
    let left = line_total - refunded_amount;
    if qty >= remaining {
        return left;
    }
    ((line_total * qty * 2 + orig_qty) / (2 * orig_qty)).min(left)
}

impl Database {
    /// The lines of a sale with their refunded quantities, for building a refund screen.
    pub fn refundable_lines(&self, sale_id: i64) -> Result<Vec<RefundableLine>> {
        self.require(Permission::Refund, "refunding sales")?;
        let mut st = self.conn.prepare(
            "SELECT i.id, i.name, i.qty, i.line_total,
                    COALESCE((SELECT SUM(qty) FROM refund_items WHERE sale_item_id = i.id), 0),
                    COALESCE((SELECT SUM(amount) FROM refund_items WHERE sale_item_id = i.id), 0)
             FROM sale_items i WHERE i.sale_id = ?1 ORDER BY i.id",
        )?;
        let rows = st.query_map([sale_id], |r| {
            Ok(RefundableLine {
                sale_item_id: r.get(0)?,
                name: r.get(1)?,
                qty: r.get(2)?,
                line_total: r.get(3)?,
                refunded_qty: r.get(4)?,
                refunded_amount: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Refunds everything still refundable on a sale.
    pub fn refund_sale(&mut self, sale_id: i64, reason: &str) -> Result<RefundReceipt> {
        self.refund_lines(sale_id, None, reason)
    }

    /// Refunds some units of some lines. Atomic: stock, ledger, audit trail and sale status change together.
    pub fn refund_items(&mut self, sale_id: i64, lines: &[RefundLine], reason: &str) -> Result<RefundReceipt> {
        if lines.is_empty() {
            return Err(Error::Invalid("choose at least one item to refund".into()));
        }
        self.refund_lines(sale_id, Some(lines), reason)
    }

    fn refund_lines(&mut self, sale_id: i64, request: Option<&[RefundLine]>, reason: &str) -> Result<RefundReceipt> {
        self.require(Permission::Refund, "refunding sales")?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (status, total): (String, i64) = tx
            .query_row("SELECT status, total FROM sales WHERE id = ?1", [sale_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|_| Error::NotFound(format!("sale {sale_id}")))?;
        if status != "completed" {
            return Err(Error::Invalid(format!("sale is already {status}")));
        }

        struct Item { id: i64, product_id: i64, qty: i64, line_total: i64, unit_cost: i64, done_qty: i64, done_amount: i64 }
        let items: Vec<Item> = {
            let mut st = tx.prepare(
                "SELECT i.id, i.product_id, i.qty, i.line_total, i.unit_cost,
                        COALESCE((SELECT SUM(qty) FROM refund_items WHERE sale_item_id = i.id), 0),
                        COALESCE((SELECT SUM(amount) FROM refund_items WHERE sale_item_id = i.id), 0)
                 FROM sale_items i WHERE i.sale_id = ?1 ORDER BY i.id",
            )?;
            let rows = st.query_map([sale_id], |r| {
                Ok(Item { id: r.get(0)?, product_id: r.get(1)?, qty: r.get(2)?, line_total: r.get(3)?,
                          unit_cost: r.get(4)?, done_qty: r.get(5)?, done_amount: r.get(6)? })
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };

        // Resolve the request into (item index, qty); duplicates of one line are added together.
        let mut wanted: BTreeMap<usize, i64> = BTreeMap::new();
        match request {
            None => {
                for (idx, it) in items.iter().enumerate() {
                    if it.qty > it.done_qty {
                        wanted.insert(idx, it.qty - it.done_qty);
                    }
                }
            }
            Some(lines) => {
                for l in lines {
                    if l.qty <= 0 {
                        return Err(Error::Invalid("refund quantity must be positive".into()));
                    }
                    let idx = items
                        .iter()
                        .position(|i| i.id == l.sale_item_id)
                        .ok_or_else(|| Error::Invalid(format!("line {} is not part of this sale", l.sale_item_id)))?;
                    *wanted.entry(idx).or_insert(0) += l.qty;
                }
            }
        }
        if wanted.is_empty() {
            return Err(Error::Invalid("nothing left to refund".into()));
        }

        let mut parts: Vec<(usize, i64, i64, i64)> = Vec::new(); // idx, qty, amount, cost
        for (&idx, &qty) in &wanted {
            let it = &items[idx];
            let remaining = it.qty - it.done_qty;
            if qty > remaining {
                return Err(Error::Invalid(format!("only {remaining} left to refund on line {}", it.id)));
            }
            let amount = line_refund_amount(it.line_total, it.qty, it.done_amount, remaining, qty);
            parts.push((idx, qty, amount, it.unit_cost * qty));
        }
        let amount_total: i64 = parts.iter().map(|p| p.2).sum();

        // Card first, up to what the customer paid by card and has not already got back.
        let card_paid: i64 = tx.query_row(
            "SELECT COALESCE(SUM(amount),0) FROM payments WHERE sale_id = ?1 AND method = 'card'",
            [sale_id],
            |r| r.get(0),
        )?;
        let card_back: i64 = tx.query_row(
            "SELECT COALESCE(SUM(card_amount),0) FROM refunds WHERE sale_id = ?1",
            [sale_id],
            |r| r.get(0),
        )?;
        // Credit sales: the part the customer never paid is cancelled from their debt first, so no
        // money goes back for it. This is limited to what they still owe (they may have paid the
        // debt off since; then that part is returned as money like any other).
        let (customer_id, sale_credit): (Option<i64>, i64) =
            tx.query_row("SELECT customer_id, credit FROM sales WHERE id = ?1", [sale_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let credit_amount = match customer_id {
            Some(cid) if sale_credit > 0 => {
                let already: i64 = tx.query_row(
                    "SELECT COALESCE(SUM(credit_amount),0) FROM refunds WHERE sale_id = ?1",
                    [sale_id],
                    |r| r.get(0),
                )?;
                let owed = crate::customers::balance_in(&tx, cid)?.max(0);
                amount_total.min(sale_credit - already).min(owed).max(0)
            }
            _ => 0,
        };
        let money_back = amount_total - credit_amount;
        let card_room = (card_paid.min(total) - card_back).max(0);
        let card_amount = money_back.min(card_room);
        let cash_amount = money_back - card_amount;

        tx.execute(
            "INSERT INTO refunds (sale_id, shift_id, cash_amount, card_amount, credit_amount, reason)
             VALUES (?1, (SELECT id FROM shifts WHERE status='open'), ?2, ?3, ?4, ?5)",
            params![sale_id, cash_amount, card_amount, credit_amount, reason],
        )?;
        let refund_id = tx.last_insert_rowid();
        if credit_amount > 0 {
            tx.execute(
                "INSERT INTO customer_ledger (customer_id, kind, amount, sale_id, refund_id, shift_id)
                 VALUES (?1, 'refund', ?2, ?3, ?4, (SELECT id FROM shifts WHERE status='open'))",
                params![customer_id, -credit_amount, sale_id, refund_id],
            )?;
        }

        let mut all_done = true;
        for (idx, qty, amount, cost) in &parts {
            let it = &items[*idx];
            tx.execute(
                "INSERT INTO refund_items (refund_id, sale_item_id, qty, amount, cost) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![refund_id, it.id, qty, amount, cost],
            )?;
            tx.execute("UPDATE products SET stock = stock + ?1 WHERE id = ?2", params![qty, it.product_id])?;
            tx.execute(
                "INSERT INTO stock_movements (product_id, delta, reason, sale_id) VALUES (?1, ?2, 'refund', ?3)",
                params![it.product_id, qty, sale_id],
            )?;
        }
        for (idx, it) in items.iter().enumerate() {
            let now_done = it.done_qty + wanted.get(&idx).copied().unwrap_or(0);
            if now_done < it.qty {
                all_done = false;
            }
        }
        if all_done {
            tx.execute("UPDATE sales SET status = 'refunded' WHERE id = ?1", [sale_id])?;
        }
        let action = if all_done { "sale_refunded" } else { "sale_partially_refunded" };
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES (?1, ?2)",
            params![action, format!("sale={sale_id} cash={cash_amount} card={card_amount} credit={credit_amount} reason={reason}")],
        )?;
        tx.commit()?;
        Ok(RefundReceipt { sale_id, cash_amount, card_amount, credit_amount, complete: all_done })
    }
}
