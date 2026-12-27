//! Read-only reporting. Day/month boundaries use the machine's local time zone (SQLite `localtime`),
//! so a sale at 23:30 in Algeria is counted on that day, not the next UTC day.

use crate::users::Permission;
use crate::{Database, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grain {
    Day,
    Month,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PeriodRow {
    /// `YYYY-MM-DD` or `YYYY-MM`.
    pub period: String,
    pub sales: i64,
    pub revenue: i64,
    pub profit: i64,
    /// Net cash taken (after change) and card payments, completed sales only.
    pub cash: i64,
    pub card: i64,
    /// Sold on credit (dette), net of debt cancelled by refunds. revenue = cash + card + credit.
    pub credit: i64,
    /// Money refunded in this period (refunds are counted on the day they are issued).
    pub refunded: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TopProduct {
    pub name: String,
    pub qty: i64,
    pub revenue: i64,
    pub profit: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dashboard {
    pub today_sales: i64,
    pub today_revenue: i64,
    pub today_profit: i64,
    pub month_revenue: i64,
    pub month_profit: i64,
    pub low_stock_count: i64,
    /// Current stock valued at cost price.
    pub stock_value: i64,
}

impl Database {
    /// Most recent `limit` periods with at least one sale or refund, newest first.
    pub fn period_report(&self, grain: Grain, limit: i64) -> Result<Vec<PeriodRow>> {
        self.require(Permission::ViewReports, "viewing reports")?;
        let fmt = match grain {
            Grain::Day => "%Y-%m-%d",
            Grain::Month => "%Y-%m",
        };
        // `fmt` is chosen from a closed enum above, never user input.
        let sql = format!(
            "WITH sale_rows AS (
                SELECT strftime('{fmt}', s.created_at, 'localtime') AS p,
                       s.total - (SELECT COALESCE(SUM(ri.amount), 0) FROM refund_items ri JOIN refunds r ON r.id = ri.refund_id WHERE r.sale_id = s.id) AS total,
                       (SELECT COALESCE(SUM(line_total - unit_cost * qty), 0) FROM sale_items WHERE sale_id = s.id)
                         - (SELECT COALESCE(SUM(ri.amount - ri.cost), 0) FROM refund_items ri JOIN refunds r ON r.id = ri.refund_id WHERE r.sale_id = s.id) AS profit,
                       (SELECT COALESCE(SUM(amount), 0) FROM payments WHERE sale_id = s.id AND method = 'cash') - s.change_given
                         - (SELECT COALESCE(SUM(cash_amount), 0) FROM refunds WHERE sale_id = s.id) AS cash,
                       (SELECT COALESCE(SUM(amount), 0) FROM payments WHERE sale_id = s.id AND method = 'card')
                         - (SELECT COALESCE(SUM(card_amount), 0) FROM refunds WHERE sale_id = s.id) AS card,
                       s.credit - (SELECT COALESCE(SUM(credit_amount), 0) FROM refunds WHERE sale_id = s.id) AS credit
                FROM sales s WHERE s.status = 'completed'
             ),
             sale_agg AS (
                SELECT p, COUNT(*) n, SUM(total) revenue, SUM(profit) profit, SUM(cash) cash, SUM(card) card, SUM(credit) credit
                FROM sale_rows GROUP BY p
             ),
             refund_agg AS (
                SELECT strftime('{fmt}', created_at, 'localtime') p, SUM(cash_amount + card_amount) refunded
                FROM refunds GROUP BY p
             ),
             periods AS (SELECT p FROM sale_agg UNION SELECT p FROM refund_agg)
             SELECT periods.p,
                    COALESCE(n, 0), COALESCE(revenue, 0), COALESCE(profit, 0),
                    COALESCE(cash, 0), COALESCE(card, 0), COALESCE(refunded, 0), COALESCE(credit, 0)
             FROM periods
             LEFT JOIN sale_agg ON sale_agg.p = periods.p
             LEFT JOIN refund_agg ON refund_agg.p = periods.p
             ORDER BY periods.p DESC LIMIT ?1"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([limit], |r| {
            Ok(PeriodRow {
                period: r.get(0)?,
                sales: r.get(1)?,
                revenue: r.get(2)?,
                profit: r.get(3)?,
                cash: r.get(4)?,
                card: r.get(5)?,
                refunded: r.get(6)?,
                credit: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Best sellers over the last `days` days (completed sales only), by revenue.
    pub fn top_products(&self, days: i64, limit: i64) -> Result<Vec<TopProduct>> {
        self.require(Permission::ViewReports, "viewing reports")?;
        let mut st = self.conn.prepare(
            "WITH net AS (
                SELECT i.product_id, i.name, i.unit_cost, i.sale_id,
                       i.qty - COALESCE((SELECT SUM(qty) FROM refund_items WHERE sale_item_id = i.id), 0) AS qty,
                       i.line_total - COALESCE((SELECT SUM(amount) FROM refund_items WHERE sale_item_id = i.id), 0) AS line_total
                FROM sale_items i)
             SELECT i.name, SUM(i.qty), SUM(i.line_total), SUM(i.line_total - i.unit_cost * i.qty)
             FROM net i JOIN sales s ON s.id = i.sale_id
             WHERE s.status = 'completed'
               AND date(s.created_at, 'localtime') >= date('now', 'localtime', '-' || (?1 - 1) || ' days')
             GROUP BY i.product_id, i.name
             ORDER BY SUM(i.line_total) DESC, i.name LIMIT ?2",
        )?;
        let rows = st.query_map([days, limit], |r| {
            Ok(TopProduct { name: r.get(0)?, qty: r.get(1)?, revenue: r.get(2)?, profit: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn dashboard(&self) -> Result<Dashboard> {
        self.require(Permission::ViewReports, "viewing reports")?;
        let agg = |period_fmt: &str, now_fmt: &str| -> Result<(i64, i64, i64)> {
            Ok(self.conn.query_row(
                &format!(
                    "SELECT COUNT(*),
                            COALESCE(SUM(total - (SELECT COALESCE(SUM(ri.amount),0) FROM refund_items ri JOIN refunds r ON r.id = ri.refund_id WHERE r.sale_id = s.id)),0),
                            COALESCE(SUM((SELECT SUM(line_total - unit_cost * qty) FROM sale_items WHERE sale_id = s.id)
                                       - (SELECT COALESCE(SUM(ri.amount - ri.cost),0) FROM refund_items ri JOIN refunds r ON r.id = ri.refund_id WHERE r.sale_id = s.id)),0)
                     FROM sales s WHERE status = 'completed'
                       AND strftime('{period_fmt}', created_at, 'localtime') = strftime('{now_fmt}', 'now', 'localtime')"
                ),
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        };
        let (today_sales, today_revenue, today_profit) = agg("%Y-%m-%d", "%Y-%m-%d")?;
        let (_, month_revenue, month_profit) = agg("%Y-%m", "%Y-%m")?;
        let (low_stock_count, stock_value): (i64, i64) = self.conn.query_row(
            "SELECT COALESCE(SUM(stock <= low_stock_threshold), 0), COALESCE(SUM(MAX(stock, 0) * cost), 0)
             FROM products WHERE active = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Dashboard { today_sales, today_revenue, today_profit, month_revenue, month_profit, low_stock_count, stock_value })
    }
}

/// Sales of one category over a period. `category` is `None` for products without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryRow {
    pub category: Option<String>,
    pub qty: i64,
    pub revenue: i64,
    pub profit: i64,
}

impl Database {
    /// Revenue, profit and units per category for sales dated between two local days (inclusive),
    /// net of refunds (partial refunds reduce it, fully refunded sales drop out). Uses each product's
    /// *current* category, so recategorising a product also moves its past sales. Best seller first.
    pub fn category_report(&self, from: &str, to: &str) -> Result<Vec<CategoryRow>> {
        self.require(Permission::ViewReports, "viewing reports")?;
        crate::csvio::check_date(self, from)?;
        crate::csvio::check_date(self, to)?;
        let mut st = self.conn.prepare(
            "WITH net AS (
                SELECT i.product_id, i.unit_cost,
                       i.qty - COALESCE((SELECT SUM(qty) FROM refund_items WHERE sale_item_id = i.id), 0) AS qty,
                       i.line_total - COALESCE((SELECT SUM(amount) FROM refund_items WHERE sale_item_id = i.id), 0) AS revenue
                FROM sale_items i JOIN sales s ON s.id = i.sale_id
                WHERE s.status = 'completed' AND date(s.created_at, 'localtime') BETWEEN ?1 AND ?2)
             SELECT c.name, SUM(n.qty), SUM(n.revenue), SUM(n.revenue - n.unit_cost * n.qty)
             FROM net n
             JOIN products p ON p.id = n.product_id
             LEFT JOIN categories c ON c.id = p.category_id
             GROUP BY p.category_id
             ORDER BY SUM(n.revenue) DESC, c.name",
        )?;
        let rows = st.query_map([from, to], |r| {
            Ok(CategoryRow { category: r.get(0)?, qty: r.get(1)?, revenue: r.get(2)?, profit: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The same figures as CSV, with a TOTAL row. Uncategorized products are labelled "(none)".
    pub fn export_category_csv(&self, from: &str, to: &str, fmt: crate::csvio::CsvFormat) -> Result<Vec<u8>> {
        use crate::csvio::{Cell, Out};
        self.require(Permission::ViewReports, "exporting reports")?;
        let rows = self.category_report(from, to)?;
        let mut o = Out::new(fmt, &["category", "units", "revenue", "profit"])?;
        let (mut q, mut r, mut p) = (0, 0, 0);
        for row in &rows {
            o.row(vec![
                Cell::Text(row.category.clone().unwrap_or_else(|| "(none)".into())),
                Cell::Int(row.qty), Cell::Money(row.revenue), Cell::Money(row.profit),
            ])?;
            q += row.qty;
            r += row.revenue;
            p += row.profit;
        }
        o.row(vec![Cell::Text("TOTAL".into()), Cell::Int(q), Cell::Money(r), Cell::Money(p)])?;
        o.finish()
    }
}
