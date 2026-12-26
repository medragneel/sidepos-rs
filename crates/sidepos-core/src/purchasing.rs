//! Suppliers and purchasing. A purchase order starts as a draft; receiving it adds the goods to
//! stock (one movement per line), sets each product's cost to what was paid, and adds the total to
//! what the shop owes the supplier. That debt is the sum of an append-only ledger, so every number
//! can be explained. Payments to suppliers reduce it; cash paid while a shift is open comes out of
//! the drawer, so the shift's expected cash still balances.

use crate::model::{Money, Product};
use crate::users::Permission;
use crate::{Database, Error, Result};
use rusqlite::{params, TransactionBehavior};

const MAX_QTY: i64 = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub phone: String,
    pub note: String,
    pub active: bool,
    /// What the shop owes this supplier now (never negative).
    pub balance: Money,
}

#[derive(Debug, Clone, Default)]
pub struct NewSupplier {
    pub name: String,
    pub phone: String,
    pub note: String,
}

/// How a supplier was paid. Cash paid during an open shift comes out of the drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplierPay {
    Cash,
    Bank,
}

impl SupplierPay {
    pub fn as_str(self) -> &'static str {
        match self {
            SupplierPay::Cash => "cash",
            SupplierPay::Bank => "bank",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PurchaseLine {
    pub product_id: i64,
    pub sku: String,
    pub name: String,
    pub qty: i64,
    pub unit_cost: Money,
}

/// What the person enters: product, quantity, cost per unit.
#[derive(Debug, Clone, PartialEq)]
pub struct PurchaseLineInput {
    pub product_id: i64,
    pub qty: i64,
    pub unit_cost: Money,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PurchaseOrder {
    pub id: i64,
    pub number: String,
    pub supplier_id: i64,
    pub supplier: String,
    /// `draft`, `received` or `cancelled`.
    pub status: String,
    pub note: String,
    pub created_at: String,
    pub received_at: Option<String>,
    pub total: Money,
    pub lines: Vec<PurchaseLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PurchaseSummary {
    pub id: i64,
    pub number: String,
    pub supplier: String,
    pub status: String,
    pub created_at: String,
    pub total: Money,
    pub lines: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SupplierEntry {
    pub id: i64,
    pub created_at: String,
    /// `purchase`, `payment` or `adjustment`.
    pub kind: String,
    /// Positive: we owe more. Negative: we owe less.
    pub amount: Money,
    pub method: Option<String>,
    pub purchase_number: Option<String>,
    pub note: String,
    pub user: Option<String>,
    pub balance_after: Money,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PayableRow {
    pub supplier_id: i64,
    pub name: String,
    pub phone: String,
    pub balance: Money,
    pub last_activity: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PayablesReport {
    pub rows: Vec<PayableRow>,
    pub total: Money,
}

/// A product that is at or below its low-stock level, with a suggested order quantity.
#[derive(Debug, Clone, PartialEq)]
pub struct Reorder {
    pub product: Product,
    pub suggested_qty: i64,
}

const OWED_SQL: &str = "COALESCE((SELECT SUM(amount) FROM supplier_ledger WHERE supplier_id = s.id), 0)";

fn owed_in(conn: &rusqlite::Connection, supplier_id: i64) -> rusqlite::Result<Money> {
    conn.query_row("SELECT COALESCE(SUM(amount), 0) FROM supplier_ledger WHERE supplier_id = ?1", [supplier_id], |r| r.get(0))
}

fn clean(s: &NewSupplier) -> Result<NewSupplier> {
    let name = s.name.trim().to_string();
    if name.is_empty() {
        return Err(Error::Invalid("supplier name is required".into()));
    }
    if name.chars().count() > 100 || s.phone.chars().count() > 30 || s.note.chars().count() > 500 {
        return Err(Error::Invalid("supplier name, phone or note is too long".into()));
    }
    Ok(NewSupplier { name, phone: s.phone.trim().to_string(), note: s.note.trim().to_string() })
}

fn check_lines(lines: &[PurchaseLineInput]) -> Result<()> {
    if lines.is_empty() {
        return Err(Error::Invalid("a purchase needs at least one product".into()));
    }
    let mut seen = std::collections::HashSet::new();
    for l in lines {
        if l.qty < 1 {
            return Err(Error::Invalid("quantity must be at least 1".into()));
        }
        if l.qty > MAX_QTY {
            return Err(Error::Invalid("quantity is too large".into()));
        }
        if l.unit_cost < 0 {
            return Err(Error::Invalid("unit cost cannot be negative".into()));
        }
        if !seen.insert(l.product_id) {
            return Err(Error::Invalid("the same product appears twice in the purchase".into()));
        }
    }
    Ok(())
}

fn row_to_supplier(r: &rusqlite::Row) -> rusqlite::Result<Supplier> {
    Ok(Supplier { id: r.get(0)?, name: r.get(1)?, phone: r.get(2)?, note: r.get(3)?, active: r.get::<_, i64>(4)? != 0, balance: r.get(5)? })
}

impl Database {
    // ------------------------------------------------------------ suppliers

    pub fn add_supplier(&mut self, s: &NewSupplier) -> Result<i64> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let s = clean(s)?;
        let key = s.name.to_lowercase();
        let tx = self.conn.transaction()?;
        let dup: i64 = tx.query_row("SELECT COUNT(*) FROM suppliers WHERE name_key = ?1", [&key], |r| r.get(0))?;
        if dup > 0 {
            return Err(Error::Invalid("a supplier with that name already exists".into()));
        }
        tx.execute("INSERT INTO suppliers (name, name_key, phone, note) VALUES (?1, ?2, ?3, ?4)", params![s.name, key, s.phone, s.note])?;
        let id = tx.last_insert_rowid();
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('supplier_added', ?1)", [format!("supplier={id} name={}", s.name)])?;
        tx.commit()?;
        Ok(id)
    }

    pub fn update_supplier(&mut self, id: i64, s: &NewSupplier) -> Result<()> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let s = clean(s)?;
        let key = s.name.to_lowercase();
        let tx = self.conn.transaction()?;
        let dup: i64 = tx.query_row("SELECT COUNT(*) FROM suppliers WHERE name_key = ?1 AND id <> ?2", params![key, id], |r| r.get(0))?;
        if dup > 0 {
            return Err(Error::Invalid("a supplier with that name already exists".into()));
        }
        let n = tx.execute(
            "UPDATE suppliers SET name=?1, name_key=?2, phone=?3, note=?4 WHERE id=?5",
            params![s.name, key, s.phone, s.note, id],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("supplier {id}")));
        }
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('supplier_updated', ?1)", [format!("supplier={id}")])?;
        tx.commit()?;
        Ok(())
    }

    /// Suppliers are never deleted (their ledger is history); hiding removes them from the order form.
    pub fn set_supplier_active(&mut self, id: i64, active: bool) -> Result<()> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let tx = self.conn.transaction()?;
        let n = tx.execute("UPDATE suppliers SET active = ?1 WHERE id = ?2", params![active as i64, id])?;
        if n == 0 {
            return Err(Error::NotFound(format!("supplier {id}")));
        }
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('supplier_active_changed', ?1)", [format!("supplier={id} active={}", active as i64)])?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_suppliers(&self, search: &str, include_inactive: bool) -> Result<Vec<Supplier>> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let needle = search.trim().to_lowercase();
        let sql = format!("SELECT s.id, s.name, s.phone, s.note, s.active, {OWED_SQL} FROM suppliers s WHERE (?1 OR s.active = 1)");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params![include_inactive], row_to_supplier)?;
        let mut out = Vec::new();
        for r in rows {
            let s = r?;
            if needle.is_empty() || s.name.to_lowercase().contains(&needle) || s.phone.contains(&needle) {
                out.push(s);
            }
        }
        out.sort_by_key(|s| (s.name.to_lowercase(), s.id));
        Ok(out)
    }

    pub fn get_supplier(&self, id: i64) -> Result<Supplier> {
        let sql = format!("SELECT s.id, s.name, s.phone, s.note, s.active, {OWED_SQL} FROM suppliers s WHERE s.id = ?1");
        self.conn.query_row(&sql, [id], row_to_supplier).map_err(|_| Error::NotFound(format!("supplier {id}")))
    }

    // ------------------------------------------------------------ purchase orders

    fn active_supplier(tx: &rusqlite::Connection, id: i64) -> Result<()> {
        let active: i64 = tx
            .query_row("SELECT active FROM suppliers WHERE id = ?1", [id], |r| r.get(0))
            .map_err(|_| Error::NotFound(format!("supplier {id}")))?;
        if active == 0 {
            return Err(Error::Invalid("this supplier is hidden; show the supplier again first".into()));
        }
        Ok(())
    }

    fn write_lines(tx: &rusqlite::Connection, order_id: i64, lines: &[PurchaseLineInput]) -> Result<()> {
        tx.execute("DELETE FROM purchase_lines WHERE order_id = ?1", [order_id])?;
        for l in lines {
            tx.query_row("SELECT 1 FROM products WHERE id = ?1", [l.product_id], |_| Ok(()))
                .map_err(|_| Error::NotFound(format!("product {}", l.product_id)))?;
            tx.execute(
                "INSERT INTO purchase_lines (order_id, product_id, qty, unit_cost) VALUES (?1, ?2, ?3, ?4)",
                params![order_id, l.product_id, l.qty, l.unit_cost],
            )?;
        }
        Ok(())
    }

    /// Saves a new draft purchase order.
    pub fn create_purchase(&mut self, supplier_id: i64, note: &str, lines: &[PurchaseLineInput]) -> Result<i64> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        check_lines(lines)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::active_supplier(&tx, supplier_id)?;
        tx.execute("INSERT INTO purchase_orders (supplier_id, note) VALUES (?1, ?2)", params![supplier_id, note.trim()])?;
        let id = tx.last_insert_rowid();
        Self::write_lines(&tx, id, lines)?;
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('purchase_created', ?1)", [format!("purchase={id} supplier={supplier_id}")])?;
        tx.commit()?;
        Ok(id)
    }

    /// Replaces the supplier, note and lines of a draft.
    pub fn update_purchase(&mut self, id: i64, supplier_id: i64, note: &str, lines: &[PurchaseLineInput]) -> Result<()> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        check_lines(lines)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_draft(&tx, id)?;
        Self::active_supplier(&tx, supplier_id)?;
        tx.execute("UPDATE purchase_orders SET supplier_id = ?1, note = ?2 WHERE id = ?3", params![supplier_id, note.trim(), id])?;
        Self::write_lines(&tx, id, lines)?;
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('purchase_updated', ?1)", [format!("purchase={id}")])?;
        tx.commit()?;
        Ok(())
    }

    fn require_draft(tx: &rusqlite::Connection, id: i64) -> Result<()> {
        let status: String = tx
            .query_row("SELECT status FROM purchase_orders WHERE id = ?1", [id], |r| r.get(0))
            .map_err(|_| Error::NotFound(format!("purchase {id}")))?;
        if status != "draft" {
            return Err(Error::Invalid("only a draft purchase can be changed".into()));
        }
        Ok(())
    }

    pub fn cancel_purchase(&mut self, id: i64) -> Result<()> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_draft(&tx, id)?;
        tx.execute("UPDATE purchase_orders SET status = 'cancelled' WHERE id = ?1", [id])?;
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('purchase_cancelled', ?1)", [format!("purchase={id}")])?;
        tx.commit()?;
        Ok(())
    }

    /// Receives a draft: stock goes up, each product's cost becomes what was paid per unit, and the
    /// total is added to what we owe the supplier. `paid_now` (0 = nothing) is recorded as a payment
    /// in the same transaction. Everything happens together or not at all.
    pub fn receive_purchase(&mut self, id: i64, paid_now: Money, method: SupplierPay) -> Result<Money> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        if paid_now > 0 {
            self.require(Permission::PaySuppliers, "paying suppliers")?;
        }
        if paid_now < 0 {
            return Err(Error::Invalid("paid now cannot be negative".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_draft(&tx, id)?;
        let supplier_id: i64 = tx.query_row("SELECT supplier_id FROM purchase_orders WHERE id = ?1", [id], |r| r.get(0))?;
        Self::active_supplier(&tx, supplier_id)?;
        let lines: Vec<(i64, i64, Money)> = {
            let mut st = tx.prepare("SELECT product_id, qty, unit_cost FROM purchase_lines WHERE order_id = ?1 ORDER BY id")?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if lines.is_empty() {
            return Err(Error::Invalid("a purchase needs at least one product".into()));
        }
        let mut total: Money = 0;
        for (product_id, qty, unit_cost) in &lines {
            tx.execute("UPDATE products SET stock = stock + ?1, cost = ?2 WHERE id = ?3", params![qty, unit_cost, product_id])?;
            tx.execute(
                "INSERT INTO stock_movements (product_id, delta, reason, purchase_id) VALUES (?1, ?2, 'purchase', ?3)",
                params![product_id, qty, id],
            )?;
            total += qty * unit_cost;
        }
        if paid_now > total {
            return Err(Error::Invalid("paid now cannot be more than the purchase total".into()));
        }
        tx.execute(
            "UPDATE purchase_orders SET status = 'received', total = ?1,
                    received_at = strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                    received_by = (SELECT user_id FROM session_actor)
             WHERE id = ?2",
            params![total, id],
        )?;
        if total > 0 {
            tx.execute(
                "INSERT INTO supplier_ledger (supplier_id, kind, amount, order_id) VALUES (?1, 'purchase', ?2, ?3)",
                params![supplier_id, total, id],
            )?;
        }
        if paid_now > 0 {
            tx.execute(
                "INSERT INTO supplier_ledger (supplier_id, kind, amount, method, order_id, shift_id, note)
                 VALUES (?1, 'payment', ?2, ?3, ?4, (SELECT id FROM shifts WHERE status = 'open'), 'paid at reception')",
                params![supplier_id, -paid_now, method.as_str(), id],
            )?;
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('purchase_received', ?1)",
            [format!("purchase={id} supplier={supplier_id} total={total} paid={paid_now}")],
        )?;
        tx.commit()?;
        Ok(total)
    }

    pub fn get_purchase(&self, id: i64) -> Result<PurchaseOrder> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let mut po = self
            .conn
            .query_row(
                "SELECT o.id, o.number, o.supplier_id, s.name, o.status, o.note, o.created_at, o.received_at, o.total
                 FROM purchase_orders o JOIN suppliers s ON s.id = o.supplier_id WHERE o.id = ?1",
                [id],
                |r| {
                    Ok(PurchaseOrder {
                        id: r.get(0)?, number: r.get(1)?, supplier_id: r.get(2)?, supplier: r.get(3)?, status: r.get(4)?,
                        note: r.get(5)?, created_at: r.get(6)?, received_at: r.get(7)?, total: r.get(8)?, lines: vec![],
                    })
                },
            )
            .map_err(|_| Error::NotFound(format!("purchase {id}")))?;
        let mut st = self.conn.prepare(
            "SELECT l.product_id, p.sku, p.name, l.qty, l.unit_cost FROM purchase_lines l
             JOIN products p ON p.id = l.product_id WHERE l.order_id = ?1 ORDER BY l.id",
        )?;
        po.lines = st
            .query_map([id], |r| Ok(PurchaseLine { product_id: r.get(0)?, sku: r.get(1)?, name: r.get(2)?, qty: r.get(3)?, unit_cost: r.get(4)? }))?
            .collect::<rusqlite::Result<_>>()?;
        if po.status == "draft" {
            po.total = po.lines.iter().map(|l| l.qty * l.unit_cost).sum();
        }
        Ok(po)
    }

    /// Newest first; `supplier` narrows to one supplier.
    pub fn list_purchases(&self, supplier: Option<i64>, limit: i64) -> Result<Vec<PurchaseSummary>> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let mut st = self.conn.prepare(
            "SELECT o.id, o.number, s.name, o.status, o.created_at,
                    CASE o.status WHEN 'draft' THEN COALESCE((SELECT SUM(qty * unit_cost) FROM purchase_lines WHERE order_id = o.id), 0) ELSE o.total END,
                    (SELECT COUNT(*) FROM purchase_lines WHERE order_id = o.id)
             FROM purchase_orders o JOIN suppliers s ON s.id = o.supplier_id
             WHERE (?1 IS NULL OR o.supplier_id = ?1) ORDER BY o.id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![supplier, limit.clamp(1, 1000)], |r| {
            Ok(PurchaseSummary { id: r.get(0)?, number: r.get(1)?, supplier: r.get(2)?, status: r.get(3)?, created_at: r.get(4)?, total: r.get(5)?, lines: r.get(6)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Active products at or below their low-stock level, with a quantity that brings them to twice the level.
    pub fn reorder_suggestions(&self) -> Result<Vec<Reorder>> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let mut st = self.conn.prepare(
            "SELECT * FROM products WHERE active = 1 AND low_stock_threshold > 0 AND stock <= low_stock_threshold ORDER BY name",
        )?;
        let rows = st.query_map([], crate::products::row_to_product)?;
        let mut out = Vec::new();
        for p in rows {
            let p = p?;
            let suggested_qty = (p.low_stock_threshold * 2 - p.stock).max(1);
            out.push(Reorder { product: p, suggested_qty });
        }
        Ok(out)
    }

    // ------------------------------------------------------------ what we owe

    /// Pays a supplier. Paying more than is owed is refused. Cash paid while a shift is open is
    /// taken out of that shift's expected cash.
    pub fn pay_supplier(&mut self, supplier_id: i64, amount: Money, method: SupplierPay, note: &str) -> Result<Money> {
        self.require(Permission::PaySuppliers, "paying suppliers")?;
        if amount <= 0 {
            return Err(Error::Invalid("payment to the supplier must be more than 0".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.query_row("SELECT 1 FROM suppliers WHERE id = ?1", [supplier_id], |_| Ok(()))
            .map_err(|_| Error::NotFound(format!("supplier {supplier_id}")))?;
        let owed = owed_in(&tx, supplier_id)?;
        if amount > owed {
            return Err(Error::Invalid("payment is more than we owe the supplier".into()));
        }
        tx.execute(
            "INSERT INTO supplier_ledger (supplier_id, kind, amount, method, shift_id, note)
             VALUES (?1, 'payment', ?2, ?3, (SELECT id FROM shifts WHERE status = 'open'), ?4)",
            params![supplier_id, -amount, method.as_str(), note.trim()],
        )?;
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('supplier_payment', ?1)",
            [format!("supplier={supplier_id} amount={amount} method={}", method.as_str())],
        )?;
        tx.commit()?;
        Ok(owed - amount)
    }

    /// Owner-only correction (`delta` > 0 we owe more, < 0 less). A reason is mandatory.
    pub fn adjust_supplier_debt(&mut self, supplier_id: i64, delta: Money, note: &str) -> Result<Money> {
        self.require(Permission::AdjustDebt, "adjusting customer debt")?;
        if delta == 0 {
            return Err(Error::Invalid("adjustment cannot be 0".into()));
        }
        if note.trim().is_empty() {
            return Err(Error::Invalid("a reason is required for a debt adjustment".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.query_row("SELECT 1 FROM suppliers WHERE id = ?1", [supplier_id], |_| Ok(()))
            .map_err(|_| Error::NotFound(format!("supplier {supplier_id}")))?;
        let owed = owed_in(&tx, supplier_id)?;
        if owed + delta < 0 {
            return Err(Error::Invalid("the debt cannot go below zero".into()));
        }
        tx.execute(
            "INSERT INTO supplier_ledger (supplier_id, kind, amount, note) VALUES (?1, 'adjustment', ?2, ?3)",
            params![supplier_id, delta, note.trim()],
        )?;
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('supplier_debt_adjusted', ?1)",
            [format!("supplier={supplier_id} delta={delta} reason={}", note.trim())],
        )?;
        tx.commit()?;
        Ok(owed + delta)
    }

    pub fn supplier_statement(&self, supplier_id: i64) -> Result<Vec<SupplierEntry>> {
        self.require(Permission::ManagePurchasing, "managing suppliers and purchases")?;
        let mut st = self.conn.prepare(
            "SELECT l.id, l.created_at, l.kind, l.amount, l.method, o.number, l.note, u.name
             FROM supplier_ledger l
             LEFT JOIN purchase_orders o ON o.id = l.order_id
             LEFT JOIN users u ON u.id = l.user_id
             WHERE l.supplier_id = ?1 ORDER BY l.id",
        )?;
        let mut running = 0;
        let rows = st.query_map([supplier_id], |r| {
            Ok(SupplierEntry {
                id: r.get(0)?, created_at: r.get(1)?, kind: r.get(2)?, amount: r.get(3)?, method: r.get(4)?,
                purchase_number: r.get(5)?, note: r.get(6)?, user: r.get(7)?, balance_after: 0,
            })
        })?;
        let mut out = Vec::new();
        for e in rows {
            let mut e = e?;
            running += e.amount;
            e.balance_after = running;
            out.push(e);
        }
        Ok(out)
    }

    /// Who the shop owes money, biggest first (hidden suppliers included).
    pub fn payables_report(&self) -> Result<PayablesReport> {
        self.require(Permission::ViewReports, "viewing reports")?;
        let sql = format!(
            "SELECT s.id, s.name, s.phone, {OWED_SQL} AS bal,
                    COALESCE((SELECT MAX(created_at) FROM supplier_ledger WHERE supplier_id = s.id AND kind IN ('purchase','payment')), '')
             FROM suppliers s WHERE bal > 0 ORDER BY bal DESC, lower(s.name)"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows: Vec<PayableRow> = st
            .query_map([], |r| {
                Ok(PayableRow {
                    supplier_id: r.get(0)?, name: r.get(1)?, phone: r.get(2)?, balance: r.get(3)?,
                    last_activity: r.get::<_, String>(4)?.chars().take(10).collect(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let total = rows.iter().map(|r| r.balance).sum();
        Ok(PayablesReport { rows, total })
    }

    pub fn export_payables_csv(&self, fmt: crate::csvio::CsvFormat) -> Result<Vec<u8>> {
        use crate::csvio::{Cell, Out};
        self.require(Permission::ViewReports, "exporting reports")?;
        let rep = self.payables_report()?;
        let mut o = Out::new(fmt, &["supplier", "phone", "we_owe", "last_activity"])?;
        for r in &rep.rows {
            o.row(vec![Cell::Text(r.name.clone()), Cell::Text(r.phone.clone()), Cell::Money(r.balance), Cell::Text(r.last_activity.clone())])?;
        }
        o.row(vec![Cell::Text("TOTAL".into()), Cell::Text(String::new()), Cell::Money(rep.total), Cell::Text(String::new())])?;
        o.finish()
    }
}
