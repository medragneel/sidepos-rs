//! Customers and credit ("dette"). A customer's debt is the sum of their ledger entries:
//! sales put on account add to it, payments, refunds of credit sales and corrections reduce it.
//! The ledger is append-only, so the history of a debt can always be explained.

use crate::model::{Money, PaymentMethod};
use crate::users::Permission;
use crate::{Database, Error, Result};
use rusqlite::{params, TransactionBehavior};

#[derive(Debug, Clone, PartialEq)]
pub struct Customer {
    pub id: i64,
    pub name: String,
    pub phone: String,
    pub note: String,
    /// Most the customer may owe; `None` = no limit.
    pub credit_limit: Option<Money>,
    pub active: bool,
    /// What the customer owes now (never negative).
    pub balance: Money,
}

#[derive(Debug, Clone, Default)]
pub struct NewCustomer {
    pub name: String,
    pub phone: String,
    pub note: String,
    pub credit_limit: Option<Money>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LedgerEntry {
    pub id: i64,
    pub created_at: String,
    /// `sale`, `payment`, `refund` or `adjustment`.
    pub kind: String,
    /// Positive: owes more. Negative: owes less.
    pub amount: Money,
    pub method: Option<String>,
    pub sale_id: Option<i64>,
    pub receipt_no: Option<String>,
    pub note: String,
    pub user: Option<String>,
    /// Debt right after this entry.
    pub balance_after: Money,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DebtRow {
    pub customer_id: i64,
    pub name: String,
    pub phone: String,
    pub balance: Money,
    pub credit_limit: Option<Money>,
    /// Date of the last sale or payment on the account.
    pub last_activity: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DebtReport {
    pub rows: Vec<DebtRow>,
    pub total: Money,
}

fn clean(c: &NewCustomer) -> Result<NewCustomer> {
    let name = c.name.trim().to_string();
    if name.is_empty() {
        return Err(Error::Invalid("customer name is required".into()));
    }
    if name.chars().count() > 100 || c.phone.chars().count() > 30 || c.note.chars().count() > 500 {
        return Err(Error::Invalid("customer name, phone or note is too long".into()));
    }
    if c.credit_limit.is_some_and(|l| l < 0) {
        return Err(Error::Invalid("credit limit cannot be negative".into()));
    }
    Ok(NewCustomer { name, phone: c.phone.trim().to_string(), note: c.note.trim().to_string(), credit_limit: c.credit_limit })
}

const BALANCE_SQL: &str = "COALESCE((SELECT SUM(amount) FROM customer_ledger WHERE customer_id = c.id), 0)";

/// Debt of a customer inside a transaction or plain connection.
pub(crate) fn balance_in(conn: &rusqlite::Connection, customer_id: i64) -> rusqlite::Result<Money> {
    conn.query_row("SELECT COALESCE(SUM(amount), 0) FROM customer_ledger WHERE customer_id = ?1", [customer_id], |r| r.get(0))
}

impl Database {
    fn phone_taken(&self, phone: &str, except: Option<i64>) -> Result<bool> {
        if phone.is_empty() {
            return Ok(false);
        }
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM customers WHERE phone = ?1 AND id IS NOT ?2",
            params![phone, except],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    pub fn add_customer(&mut self, c: &NewCustomer) -> Result<i64> {
        self.require(Permission::ManageCustomers, "managing customers")?;
        let c = clean(c)?;
        if self.phone_taken(&c.phone, None)? {
            return Err(Error::Invalid("a customer with that phone number already exists".into()));
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO customers (name, phone, note, credit_limit) VALUES (?1, ?2, ?3, ?4)",
            params![c.name, c.phone, c.note, c.credit_limit],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('customer_added', ?1)", [format!("customer={id} name={}", c.name)])?;
        tx.commit()?;
        Ok(id)
    }

    pub fn update_customer(&mut self, id: i64, c: &NewCustomer) -> Result<()> {
        self.require(Permission::ManageCustomers, "managing customers")?;
        let c = clean(c)?;
        if self.phone_taken(&c.phone, Some(id))? {
            return Err(Error::Invalid("a customer with that phone number already exists".into()));
        }
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE customers SET name=?1, phone=?2, note=?3, credit_limit=?4 WHERE id=?5",
            params![c.name, c.phone, c.note, c.credit_limit, id],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("customer {id}")));
        }
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('customer_updated', ?1)", [format!("customer={id}")])?;
        tx.commit()?;
        Ok(())
    }

    /// Customers are never deleted (their ledger is history); hiding them removes them from the
    /// checkout picker. A customer who still owes money can be hidden but stays in the debt report.
    pub fn set_customer_active(&mut self, id: i64, active: bool) -> Result<()> {
        self.require(Permission::ManageCustomers, "managing customers")?;
        let tx = self.conn.transaction()?;
        let n = tx.execute("UPDATE customers SET active = ?1 WHERE id = ?2", params![active as i64, id])?;
        if n == 0 {
            return Err(Error::NotFound(format!("customer {id}")));
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('customer_active_changed', ?1)",
            [format!("customer={id} active={}", active as i64)],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_customers(&self, search: &str, include_inactive: bool) -> Result<Vec<Customer>> {
        self.require(Permission::Sell, "viewing customers")?;
        // SQLite's lower()/LIKE only fold ASCII, so the text match is done here (shops have
        // hundreds of customers, not millions).
        let needle = search.trim().to_lowercase();
        let sql = format!(
            "SELECT c.id, c.name, c.phone, c.note, c.credit_limit, c.active, {BALANCE_SQL}
             FROM customers c
             WHERE (?1 OR c.active = 1)
             ORDER BY c.name COLLATE NOCASE, c.id"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params![include_inactive], row_to_customer)?;
        let mut out = Vec::new();
        for r in rows {
            let c = r?;
            if needle.is_empty() || c.name.to_lowercase().contains(&needle) || c.phone.contains(&needle) {
                out.push(c);
            }
        }
        out.sort_by_key(|c| (c.name.to_lowercase(), c.id));
        Ok(out)
    }

    pub fn get_customer(&self, id: i64) -> Result<Customer> {
        let sql = format!(
            "SELECT c.id, c.name, c.phone, c.note, c.credit_limit, c.active, {BALANCE_SQL} FROM customers c WHERE c.id = ?1"
        );
        self.conn
            .query_row(&sql, [id], row_to_customer)
            .map_err(|_| Error::NotFound(format!("customer {id}")))
    }

    /// Records money received from a customer against their debt. Paying more than is owed is
    /// refused (the extra would have nowhere to go). Cash payments are counted in the open shift's
    /// expected cash, so the drawer still balances.
    pub fn receive_payment(&mut self, customer_id: i64, amount: Money, method: PaymentMethod, note: &str) -> Result<Money> {
        self.require(Permission::ReceivePayment, "receiving payments")?;
        if amount <= 0 {
            return Err(Error::Invalid("payment must be more than 0".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.query_row("SELECT 1 FROM customers WHERE id = ?1", [customer_id], |_| Ok(()))
            .map_err(|_| Error::NotFound(format!("customer {customer_id}")))?;
        let owed = balance_in(&tx, customer_id)?;
        if amount > owed {
            return Err(Error::Invalid("payment is more than the customer owes".into()));
        }
        tx.execute(
            "INSERT INTO customer_ledger (customer_id, kind, amount, method, shift_id, note)
             VALUES (?1, 'payment', ?2, ?3, (SELECT id FROM shifts WHERE status = 'open'), ?4)",
            params![customer_id, -amount, method.as_str(), note.trim()],
        )?;
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('customer_payment', ?1)",
            [format!("customer={customer_id} amount={amount} method={}", method.as_str())],
        )?;
        tx.commit()?;
        Ok(owed - amount)
    }

    /// Owner-only correction of a debt (`delta` > 0 adds debt, < 0 removes it, e.g. a write-off).
    /// A reason is mandatory and the balance can never go below zero.
    pub fn adjust_debt(&mut self, customer_id: i64, delta: Money, note: &str) -> Result<Money> {
        self.require(Permission::AdjustDebt, "adjusting customer debt")?;
        if delta == 0 {
            return Err(Error::Invalid("adjustment cannot be 0".into()));
        }
        if note.trim().is_empty() {
            return Err(Error::Invalid("a reason is required for a debt adjustment".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.query_row("SELECT 1 FROM customers WHERE id = ?1", [customer_id], |_| Ok(()))
            .map_err(|_| Error::NotFound(format!("customer {customer_id}")))?;
        let owed = balance_in(&tx, customer_id)?;
        if owed + delta < 0 {
            return Err(Error::Invalid("the debt cannot go below zero".into()));
        }
        tx.execute(
            "INSERT INTO customer_ledger (customer_id, kind, amount, note) VALUES (?1, 'adjustment', ?2, ?3)",
            params![customer_id, delta, note.trim()],
        )?;
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('debt_adjusted', ?1)",
            [format!("customer={customer_id} delta={delta} reason={}", note.trim())],
        )?;
        tx.commit()?;
        Ok(owed + delta)
    }

    /// Full history of one customer, oldest first, with the running debt.
    pub fn customer_statement(&self, customer_id: i64) -> Result<Vec<LedgerEntry>> {
        self.require(Permission::ReceivePayment, "viewing customers")?;
        let mut st = self.conn.prepare(
            "SELECT l.id, l.created_at, l.kind, l.amount, l.method, l.sale_id, s.receipt_no, l.note, u.name
             FROM customer_ledger l
             LEFT JOIN sales s ON s.id = l.sale_id
             LEFT JOIN users u ON u.id = l.user_id
             WHERE l.customer_id = ?1 ORDER BY l.id",
        )?;
        let mut running = 0;
        let rows = st.query_map([customer_id], |r| {
            Ok(LedgerEntry {
                id: r.get(0)?, created_at: r.get(1)?, kind: r.get(2)?, amount: r.get(3)?, method: r.get(4)?,
                sale_id: r.get(5)?, receipt_no: r.get(6)?, note: r.get(7)?, user: r.get(8)?, balance_after: 0,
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

    /// Who owes money, biggest debt first, including customers that were hidden.
    pub fn debt_report(&self) -> Result<DebtReport> {
        self.require(Permission::ViewReports, "viewing reports")?;
        let sql = format!(
            "SELECT c.id, c.name, c.phone, c.credit_limit, {BALANCE_SQL} AS bal,
                    COALESCE((SELECT MAX(created_at) FROM customer_ledger WHERE customer_id = c.id AND kind IN ('sale','payment')), '')
             FROM customers c WHERE bal > 0 ORDER BY bal DESC, lower(c.name)"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows: Vec<DebtRow> = st
            .query_map([], |r| {
                Ok(DebtRow {
                    customer_id: r.get(0)?, name: r.get(1)?, phone: r.get(2)?, credit_limit: r.get(3)?,
                    balance: r.get(4)?, last_activity: r.get::<_, String>(5)?.chars().take(10).collect(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let total = rows.iter().map(|r| r.balance).sum();
        Ok(DebtReport { rows, total })
    }

    pub fn export_debts_csv(&self, fmt: crate::csvio::CsvFormat) -> Result<Vec<u8>> {
        use crate::csvio::{Cell, Out};
        self.require(Permission::ViewReports, "exporting reports")?;
        let rep = self.debt_report()?;
        let mut o = Out::new(fmt, &["customer", "phone", "owes", "credit_limit", "last_activity"])?;
        for r in &rep.rows {
            o.row(vec![
                Cell::Text(r.name.clone()), Cell::Text(r.phone.clone()), Cell::Money(r.balance),
                match r.credit_limit { Some(l) => Cell::Money(l), None => Cell::Text(String::new()) },
                Cell::Text(r.last_activity.clone()),
            ])?;
        }
        o.row(vec![Cell::Text("TOTAL".into()), Cell::Text(String::new()), Cell::Money(rep.total), Cell::Text(String::new()), Cell::Text(String::new())])?;
        o.finish()
    }
}

fn row_to_customer(r: &rusqlite::Row) -> rusqlite::Result<Customer> {
    Ok(Customer {
        id: r.get(0)?, name: r.get(1)?, phone: r.get(2)?, note: r.get(3)?, credit_limit: r.get(4)?,
        active: r.get::<_, i64>(5)? != 0, balance: r.get(6)?,
    })
}
