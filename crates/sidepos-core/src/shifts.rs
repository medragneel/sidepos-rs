use crate::{Database, Error, Result};
use rusqlite::{params, TransactionBehavior};

#[derive(Debug, Clone, PartialEq)]
pub struct Shift {
    pub id: i64,
    pub opening_cash: i64,
    pub opened_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShiftSummary {
    pub shift_id: i64,
    pub opening_cash: i64,
    pub cash_sales: i64,
    pub cash_refunds: i64,
    /// Cash received from customers paying off their debt during the shift.
    pub debt_cash: i64,
    /// Cash paid to suppliers from the drawer during this shift.
    pub supplier_cash: i64,
    pub expected_cash: i64,
    pub counted_cash: i64,
    /// counted - expected: negative = cash short, positive = cash over.
    pub difference: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RefundReceipt {
    pub sale_id: i64,
    pub cash_amount: i64,
    pub card_amount: i64,
    /// Part of the refund that cancelled the customer's debt instead of returning money.
    pub credit_amount: i64,
    /// True when nothing is left to refund on the sale (it is now marked `refunded`).
    pub complete: bool,
}

impl Database {
    pub fn current_shift(&self) -> Result<Option<Shift>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, opening_cash, opened_at FROM shifts WHERE status = 'open'")?;
        let mut rows = stmt.query_map([], |r| {
            Ok(Shift { id: r.get(0)?, opening_cash: r.get(1)?, opened_at: r.get(2)? })
        })?;
        Ok(rows.next().transpose()?)
    }

    pub fn open_shift(&mut self, opening_cash: i64) -> Result<i64> {
        self.require(crate::users::Permission::OpenShift, "opening a shift")?;
        if opening_cash < 0 {
            return Err(Error::Invalid("opening cash cannot be negative".into()));
        }
        if self.current_shift()?.is_some() {
            return Err(Error::Invalid("a shift is already open".into()));
        }
        let tx = self.conn.transaction()?;
        tx.execute("INSERT INTO shifts (opening_cash) VALUES (?1)", [opening_cash])?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('shift_opened', ?1)",
            [format!("shift={id} opening_cash={opening_cash}")],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Closes the open shift. Expected cash = opening + cash taken (net of change) - cash refunded + cash received for customer debts.
    pub fn close_shift(&mut self, counted_cash: i64) -> Result<ShiftSummary> {
        self.require(crate::users::Permission::CloseShift, "closing a shift")?;
        if counted_cash < 0 {
            return Err(Error::Invalid("counted cash cannot be negative".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (id, opening): (i64, i64) = tx
            .query_row("SELECT id, opening_cash FROM shifts WHERE status='open'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|_| Error::Invalid("no open shift".into()))?;
        let cash_in: i64 = tx.query_row(
            "SELECT COALESCE(SUM(p.amount),0) FROM payments p JOIN sales s ON s.id = p.sale_id
             WHERE s.shift_id = ?1 AND p.method = 'cash'",
            [id],
            |r| r.get(0),
        )?;
        let change: i64 = tx.query_row(
            "SELECT COALESCE(SUM(change_given),0) FROM sales WHERE shift_id = ?1",
            [id],
            |r| r.get(0),
        )?;
        let cash_refunds: i64 = tx.query_row(
            "SELECT COALESCE(SUM(cash_amount),0) FROM refunds WHERE shift_id = ?1",
            [id],
            |r| r.get(0),
        )?;
        let debt_cash: i64 = tx.query_row(
            "SELECT COALESCE(SUM(-amount),0) FROM customer_ledger
             WHERE shift_id = ?1 AND kind = 'payment' AND method = 'cash'",
            [id],
            |r| r.get(0),
        )?;
        let supplier_cash: i64 = tx.query_row(
            "SELECT COALESCE(SUM(-amount),0) FROM supplier_ledger
             WHERE shift_id = ?1 AND kind = 'payment' AND method = 'cash'",
            [id],
            |r| r.get(0),
        )?;
        let cash_sales = cash_in - change;
        let expected = opening + cash_sales - cash_refunds + debt_cash - supplier_cash;
        tx.execute(
            "UPDATE shifts SET status='closed', closed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
             expected_cash=?1, counted_cash=?2 WHERE id=?3",
            params![expected, counted_cash, id],
        )?;
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('shift_closed', ?1)",
            [format!("shift={id} expected={expected} counted={counted_cash}")],
        )?;
        tx.commit()?;
        Ok(ShiftSummary {
            shift_id: id,
            opening_cash: opening,
            cash_sales,
            cash_refunds,
            debt_cash,
            supplier_cash,
            expected_cash: expected,
            counted_cash,
            difference: counted_cash - expected,
        })
    }
}
