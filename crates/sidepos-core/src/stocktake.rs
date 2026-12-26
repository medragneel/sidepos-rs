//! Stock counts (inventaire). Starting a count snapshots the system's stock and cost for every
//! active product. People enter what they really counted (any order, any number of sessions);
//! applying the count writes one 'adjustment' stock movement per difference, atomically.
//!
//! The difference is `counted - expected`, applied on top of the *current* stock, so sales rung up
//! while the shelves were being counted are not lost. Products that were never counted are left
//! alone.

use crate::model::Money;
use crate::users::Permission;
use crate::{Database, Error, Result};
use rusqlite::{params, TransactionBehavior};

const MAX_QTY: i64 = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct CountLine {
    pub product_id: i64,
    pub sku: String,
    pub name: String,
    pub expected: i64,
    pub counted: Option<i64>,
    pub cost: Money,
}

impl CountLine {
    /// `counted - expected` (negative = missing), or `None` if not counted yet.
    pub fn difference(&self) -> Option<i64> {
        self.counted.map(|c| c - self.expected)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StockCount {
    pub id: i64,
    pub number: String,
    /// `draft`, `applied` or `cancelled`.
    pub status: String,
    pub note: String,
    pub created_at: String,
    pub applied_at: Option<String>,
    pub lines: Vec<CountLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CountSummary {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub created_at: String,
    pub note: String,
    pub lines: i64,
    pub counted: i64,
}

/// What a count adds up to (also returned when applying).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CountResult {
    pub counted_lines: i64,
    pub adjusted_lines: i64,
    pub units_over: i64,
    pub units_short: i64,
    /// Value (at cost) of the extra units and of the missing units; both are >= 0.
    pub value_over: Money,
    pub value_short: Money,
}

fn totals(lines: &[CountLine]) -> CountResult {
    let mut r = CountResult::default();
    for l in lines {
        let Some(d) = l.difference() else { continue };
        r.counted_lines += 1;
        if d > 0 {
            r.adjusted_lines += 1;
            r.units_over += d;
            r.value_over += d * l.cost;
        } else if d < 0 {
            r.adjusted_lines += 1;
            r.units_short += -d;
            r.value_short += -d * l.cost;
        }
    }
    r
}

fn load_lines(conn: &rusqlite::Connection, id: i64) -> rusqlite::Result<Vec<CountLine>> {
    let mut st = conn.prepare(
        "SELECT l.product_id, p.sku, p.name, l.expected, l.counted, l.cost
           FROM stock_count_lines l JOIN products p ON p.id = l.product_id
          WHERE l.count_id = ?1 ORDER BY p.name COLLATE NOCASE, p.sku",
    )?;
    let rows = st.query_map([id], |r| Ok(CountLine { product_id: r.get(0)?, sku: r.get(1)?, name: r.get(2)?, expected: r.get(3)?, counted: r.get(4)?, cost: r.get(5)? }))?;
    rows.collect()
}

impl StockCount {
    pub fn result(&self) -> CountResult {
        totals(&self.lines)
    }
}

impl Database {
    fn require_stock(&self) -> Result<()> {
        self.require(Permission::ManageProducts, "managing stock counts")
    }

    fn require_draft_count(conn: &rusqlite::Connection, id: i64) -> Result<()> {
        let st: String = conn
            .query_row("SELECT status FROM stock_counts WHERE id = ?1", [id], |r| r.get(0))
            .map_err(|_| Error::NotFound(format!("stock count {id}")))?;
        if st != "draft" {
            return Err(Error::Invalid("only a draft stock count can be changed".into()));
        }
        Ok(())
    }

    /// Starts a count of every active product. Returns the new count's id.
    pub fn start_count(&mut self, note: &str) -> Result<i64> {
        self.require_stock()?;
        let note = note.trim();
        if note.chars().count() > 300 {
            return Err(Error::Invalid("the note is too long".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // One open count at a time keeps "what is expected" unambiguous.
        let open: i64 = tx.query_row("SELECT COUNT(*) FROM stock_counts WHERE status = 'draft'", [], |r| r.get(0))?;
        if open > 0 {
            return Err(Error::Invalid("finish or cancel the stock count in progress first".into()));
        }
        tx.execute("INSERT INTO stock_counts (note) VALUES (?1)", [note])?;
        let id = tx.last_insert_rowid();
        let n = tx.execute(
            "INSERT INTO stock_count_lines (count_id, product_id, expected, cost)
             SELECT ?1, id, stock, cost FROM products WHERE active = 1",
            [id],
        )?;
        if n == 0 {
            return Err(Error::Invalid("there are no products to count".into()));
        }
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('stock_count_started', ?1)", [format!("count={id} products={n}")])?;
        tx.commit()?;
        Ok(id)
    }

    /// Records the counted quantity of one product (`None` clears it).
    pub fn set_counted(&mut self, count_id: i64, product_id: i64, counted: Option<i64>) -> Result<()> {
        self.require_stock()?;
        if let Some(c) = counted {
            if c < 0 {
                return Err(Error::Invalid("counted quantity cannot be negative".into()));
            }
            if c > MAX_QTY {
                return Err(Error::Invalid("quantity is too large".into()));
            }
        }
        Self::require_draft_count(&self.conn, count_id)?;
        let n = self.conn.execute(
            "UPDATE stock_count_lines SET counted = ?1 WHERE count_id = ?2 AND product_id = ?3",
            params![counted, count_id, product_id],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("product {product_id}")));
        }
        Ok(())
    }

    /// Sets every product not counted yet to what the system expects (used when the shelf matches).
    pub fn count_rest_as_expected(&mut self, count_id: i64) -> Result<i64> {
        self.require_stock()?;
        Self::require_draft_count(&self.conn, count_id)?;
        let n = self.conn.execute(
            "UPDATE stock_count_lines SET counted = expected WHERE count_id = ?1 AND counted IS NULL",
            [count_id],
        )?;
        Ok(n as i64)
    }

    pub fn get_count(&self, id: i64) -> Result<StockCount> {
        self.require_stock()?;
        let (number, status, note, created_at, applied_at) = self
            .conn
            .query_row("SELECT number, status, note, created_at, applied_at FROM stock_counts WHERE id = ?1", [id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?))
            })
            .map_err(|_| Error::NotFound(format!("stock count {id}")))?;
        let lines = load_lines(&self.conn, id)?;
        Ok(StockCount { id, number, status, note, created_at, applied_at, lines })
    }

    pub fn list_counts(&self, limit: i64) -> Result<Vec<CountSummary>> {
        self.require_stock()?;
        let mut st = self.conn.prepare(
            "SELECT c.id, c.number, c.status, c.created_at, c.note,
                    (SELECT COUNT(*) FROM stock_count_lines WHERE count_id = c.id),
                    (SELECT COUNT(*) FROM stock_count_lines WHERE count_id = c.id AND counted IS NOT NULL)
               FROM stock_counts c ORDER BY c.id DESC LIMIT ?1",
        )?;
        let rows = st.query_map([limit], |r| {
            Ok(CountSummary { id: r.get(0)?, number: r.get(1)?, status: r.get(2)?, created_at: r.get(3)?, note: r.get(4)?, lines: r.get(5)?, counted: r.get(6)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn cancel_count(&mut self, id: i64) -> Result<()> {
        self.require_stock()?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_draft_count(&tx, id)?;
        tx.execute("UPDATE stock_counts SET status = 'cancelled' WHERE id = ?1", [id])?;
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('stock_count_cancelled', ?1)", [format!("count={id}")])?;
        tx.commit()?;
        Ok(())
    }

    /// Applies every difference as an adjustment movement. Refuses to run if a product would end
    /// up with negative stock (that means the count is stale or mistyped) and changes nothing then.
    pub fn apply_count(&mut self, id: i64) -> Result<CountResult> {
        self.require_stock()?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_draft_count(&tx, id)?;
        let lines: Vec<(i64, i64, i64)> = {
            let mut st = tx.prepare(
                "SELECT product_id, expected, counted FROM stock_count_lines WHERE count_id = ?1 AND counted IS NOT NULL ORDER BY id",
            )?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if lines.is_empty() {
            return Err(Error::Invalid("nothing has been counted yet".into()));
        }
        for (product_id, expected, counted) in lines {
            let delta = counted - expected;
            if delta == 0 {
                continue;
            }
            let stock: i64 = tx.query_row("SELECT stock FROM products WHERE id = ?1", [product_id], |r| r.get(0))?;
            if stock + delta < 0 {
                return Err(Error::Invalid("this count would make a product's stock negative; recount it".into()));
            }
            tx.execute("UPDATE products SET stock = stock + ?1 WHERE id = ?2", params![delta, product_id])?;
            tx.execute(
                "INSERT INTO stock_movements (product_id, delta, reason, count_id) VALUES (?1, ?2, 'adjustment', ?3)",
                params![product_id, delta, id],
            )?;
        }
        tx.execute(
            "UPDATE stock_counts SET status = 'applied', applied_at = strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                    applied_by = (SELECT user_id FROM session_actor) WHERE id = ?1",
            [id],
        )?;
        let result = totals(&load_lines(&tx, id)?);
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('stock_count_applied', ?1)",
            [format!(
                "count={id} adjusted={} over={} short={} value_over={} value_short={}",
                result.adjusted_lines, result.units_over, result.units_short, result.value_over, result.value_short
            )],
        )?;
        tx.commit()?;
        Ok(result)
    }

    /// The count as a CSV: one row per counted product that differs (or all when `all`).
    pub fn export_count_csv(&self, id: i64, only_differences: bool, fmt: crate::csvio::CsvFormat) -> Result<Vec<u8>> {
        use crate::csvio::{Cell, Out};
        self.require_stock()?;
        let c = self.get_count(id)?;
        let mut o = Out::new(fmt, &["sku", "name", "expected", "counted", "difference", "difference_value"])?;
        for l in &c.lines {
            let d = l.difference();
            if only_differences && d.unwrap_or(0) == 0 {
                continue;
            }
            o.row(vec![
                Cell::Text(l.sku.clone()),
                Cell::Text(l.name.clone()),
                Cell::Int(l.expected),
                l.counted.map(Cell::Int).unwrap_or(Cell::Text(String::new())),
                d.map(Cell::Int).unwrap_or(Cell::Text(String::new())),
                d.map(|d| Cell::Money(d * l.cost)).unwrap_or(Cell::Text(String::new())),
            ])?;
        }
        let r = c.result();
        o.row(vec![
            Cell::Text("TOTAL".into()),
            Cell::Text(String::new()),
            Cell::Text(String::new()),
            Cell::Text(String::new()),
            Cell::Int(r.units_over - r.units_short),
            Cell::Money(r.value_over - r.value_short),
        ])?;
        o.finish()
    }
}
