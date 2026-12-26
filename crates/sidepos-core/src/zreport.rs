//! End-of-day report (rapport Z). Computed live from the database for any shift, so a past shift
//! can be reprinted at any time. For a shift that is still open the same report is an "X report":
//! a look at the day so far that changes nothing.

use crate::model::Money;
use crate::receipt::{money, rows_to_print_bytes, rows_to_text, Lang, Row};
use crate::tax::TaxRow;
use crate::users::Permission;
use crate::{Database, Error, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct ShiftInfo {
    pub id: i64,
    pub opened_at: String,
    pub closed_at: Option<String>,
    pub closed: bool,
    pub expected_cash: Option<Money>,
    pub counted_cash: Option<Money>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ZReport {
    pub shift_id: i64,
    pub shop_name: String,
    pub currency: String,
    /// Local time, `YYYY-MM-DD HH:MM`.
    pub opened_at: String,
    pub closed_at: Option<String>,
    pub closed: bool,
    pub sales_count: i64,
    /// Everything sold, tax included, before refunds.
    pub sales_total: Money,
    /// Cash taken, net of change given back.
    pub cash_sales: Money,
    pub card_sales: Money,
    pub credit_sales: Money,
    pub refunds_count: i64,
    pub refunds_cash: Money,
    pub refunds_card: Money,
    pub refunds_credit: Money,
    /// Net of refunds, one row per rate.
    pub tax: Vec<TaxRow>,
    pub debt_cash: Money,
    pub debt_card: Money,
    pub supplier_cash: Money,
    pub supplier_bank: Money,
    pub opening_cash: Money,
    pub expected_cash: Money,
    pub counted_cash: Option<Money>,
}

impl ZReport {
    /// counted - expected (negative = short). `None` while the shift is open.
    pub fn difference(&self) -> Option<Money> {
        self.counted_cash.map(|c| c - self.expected_cash)
    }
}

/// Every label the report prints, so a test can check each one is translated.
pub const Z_LABELS: &[&str] = &[
    "Z REPORT", "X REPORT (shift open)", "Shift", "Opened", "Closed", "SALES", "Number of sales", "Total sales", "Cash", "Card",
    "On credit", "REFUNDS", "Number of refunds", "Refunded in cash", "Refunded on card", "Debt cancelled", "Total HT", "TVA",
    "OTHER MONEY", "Debt payments in cash", "Debt payments by card", "Paid to suppliers in cash", "Paid to suppliers by bank",
    "CASH DRAWER", "Opening cash", "+ Cash sales", "- Cash refunds", "+ Debt payments (cash)", "- Supplier payments (cash)",
    "Expected cash", "Counted cash", "Difference", "Shift still open: not counted",
];

impl ZReport {
    /// Language-independent rows: the same structure is drawn as text, HTML or raster.
    pub fn layout(&self, lang: Lang) -> Vec<Row> {
        let t = |k: &str| crate::i18n::tr(lang, k);
        let cur = |m: Money| if self.currency.is_empty() { money(m) } else { format!("{} {}", money(m), self.currency) };
        let signed = |m: Money| if m > 0 { format!("+{}", money(m)) } else { money(m) };
        let mut o = vec![
            Row::Center(self.shop_name.clone()),
            Row::Center(if self.closed { t("Z REPORT") } else { t("X REPORT (shift open)") }),
            Row::Rule,
            Row::Pair(t("Shift"), format!("#{}", self.shift_id)),
            Row::Pair(t("Opened"), self.opened_at.clone()),
        ];
        if let Some(c) = &self.closed_at {
            o.push(Row::Pair(t("Closed"), c.clone()));
        }
        o.push(Row::Rule);
        o.push(Row::Center(t("SALES")));
        o.push(Row::Pair(t("Number of sales"), self.sales_count.to_string()));
        o.push(Row::Pair(t("Total sales"), cur(self.sales_total)));
        o.push(Row::Pair(t("Cash"), money(self.cash_sales)));
        o.push(Row::Pair(t("Card"), money(self.card_sales)));
        if self.credit_sales > 0 {
            o.push(Row::Pair(t("On credit"), money(self.credit_sales)));
        }
        if self.refunds_count > 0 {
            o.push(Row::Rule);
            o.push(Row::Center(t("REFUNDS")));
            o.push(Row::Pair(t("Number of refunds"), self.refunds_count.to_string()));
            if self.refunds_cash > 0 { o.push(Row::Pair(t("Refunded in cash"), money(self.refunds_cash))); }
            if self.refunds_card > 0 { o.push(Row::Pair(t("Refunded on card"), money(self.refunds_card))); }
            if self.refunds_credit > 0 { o.push(Row::Pair(t("Debt cancelled"), money(self.refunds_credit))); }
        }
        let tax_total: Money = self.tax.iter().filter(|r| r.rate_bp > 0).map(|r| r.tax).sum();
        if tax_total > 0 {
            let ttc: Money = self.tax.iter().map(|r| r.ttc).sum();
            o.push(Row::Rule);
            o.push(Row::Pair(t("Total HT"), cur(ttc - tax_total)));
            for r in self.tax.iter().filter(|r| r.rate_bp > 0 && r.tax > 0) {
                o.push(Row::Pair(format!("{} {}%", t("TVA"), crate::tax::rate_label(r.rate_bp)), money(r.tax)));
            }
        }
        if self.debt_cash > 0 || self.debt_card > 0 || self.supplier_cash > 0 || self.supplier_bank > 0 {
            o.push(Row::Rule);
            o.push(Row::Center(t("OTHER MONEY")));
            if self.debt_cash > 0 { o.push(Row::Pair(t("Debt payments in cash"), money(self.debt_cash))); }
            if self.debt_card > 0 { o.push(Row::Pair(t("Debt payments by card"), money(self.debt_card))); }
            if self.supplier_cash > 0 { o.push(Row::Pair(t("Paid to suppliers in cash"), money(self.supplier_cash))); }
            if self.supplier_bank > 0 { o.push(Row::Pair(t("Paid to suppliers by bank"), money(self.supplier_bank))); }
        }
        o.push(Row::Rule);
        o.push(Row::Center(t("CASH DRAWER")));
        o.push(Row::Pair(t("Opening cash"), money(self.opening_cash)));
        o.push(Row::Pair(t("+ Cash sales"), money(self.cash_sales)));
        if self.refunds_cash > 0 { o.push(Row::Pair(t("- Cash refunds"), money(self.refunds_cash))); }
        if self.debt_cash > 0 { o.push(Row::Pair(t("+ Debt payments (cash)"), money(self.debt_cash))); }
        if self.supplier_cash > 0 { o.push(Row::Pair(t("- Supplier payments (cash)"), money(self.supplier_cash))); }
        o.push(Row::Pair(t("Expected cash"), cur(self.expected_cash)));
        match self.counted_cash {
            Some(c) => {
                o.push(Row::Pair(t("Counted cash"), cur(c)));
                o.push(Row::Pair(t("Difference"), signed(c - self.expected_cash)));
            }
            None => o.push(Row::Center(t("Shift still open: not counted"))),
        }
        o.push(Row::Rule);
        o
    }

    pub fn to_text(&self, width: usize, lang: Lang) -> String {
        rows_to_text(&self.layout(lang), width)
    }

    pub fn to_print_bytes(&self, paper_mm: u32, lang: Lang) -> Result<Vec<u8>> {
        rows_to_print_bytes(&self.layout(lang), paper_mm, lang)
    }
}

const LOCAL: &str = "strftime('%Y-%m-%d %H:%M', {}, 'localtime')";

impl Database {
    fn require_z(&self) -> Result<()> {
        self.require(Permission::CloseShift, "viewing the end-of-day report")
    }

    /// The latest shifts, newest first (for reprinting).
    pub fn list_shifts(&self, limit: i64) -> Result<Vec<ShiftInfo>> {
        self.require_z()?;
        let sql = format!(
            "SELECT id, {}, CASE WHEN closed_at IS NULL THEN NULL ELSE {} END, status, expected_cash, counted_cash
               FROM shifts ORDER BY id DESC LIMIT ?1",
            LOCAL.replace("{}", "opened_at"),
            LOCAL.replace("{}", "closed_at")
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([limit], |r| {
            Ok(ShiftInfo {
                id: r.get(0)?,
                opened_at: r.get(1)?,
                closed_at: r.get(2)?,
                closed: r.get::<_, String>(3)? == "closed",
                expected_cash: r.get(4)?,
                counted_cash: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The report for one shift, open (X report) or closed (Z report).
    pub fn z_report(&self, shift_id: i64) -> Result<ZReport> {
        self.require_z()?;
        let c = &self.conn;
        let sql = format!(
            "SELECT {}, CASE WHEN closed_at IS NULL THEN NULL ELSE {} END, status, opening_cash, expected_cash, counted_cash
               FROM shifts WHERE id = ?1",
            LOCAL.replace("{}", "opened_at"),
            LOCAL.replace("{}", "closed_at")
        );
        let (opened_at, closed_at, status, opening_cash, stored_expected, counted): (String, Option<String>, String, Money, Option<Money>, Option<Money>) = c
            .query_row(&sql, [shift_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .map_err(|_| Error::NotFound(format!("shift {shift_id}")))?;
        let closed = status == "closed";
        let one = |sql: &str| -> rusqlite::Result<Money> { c.query_row(sql, [shift_id], |r| r.get(0)) };

        let (sales_count, sales_total): (i64, Money) = c.query_row(
            "SELECT COUNT(*), COALESCE(SUM(total),0) FROM sales WHERE shift_id = ?1 AND status <> 'voided'",
            [shift_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // Cash is computed exactly as when the shift is closed, so the two always agree.
        let cash_in = one("SELECT COALESCE(SUM(p.amount),0) FROM payments p JOIN sales s ON s.id = p.sale_id WHERE s.shift_id = ?1 AND p.method = 'cash'")?;
        let change = one("SELECT COALESCE(SUM(change_given),0) FROM sales WHERE shift_id = ?1")?;
        let card_sales = one("SELECT COALESCE(SUM(p.amount),0) FROM payments p JOIN sales s ON s.id = p.sale_id WHERE s.shift_id = ?1 AND p.method = 'card'")?;
        let credit_sales = one("SELECT COALESCE(SUM(credit),0) FROM sales WHERE shift_id = ?1 AND status <> 'voided'")?;
        let (refunds_count, refunds_cash, refunds_card, refunds_credit): (i64, Money, Money, Money) = c.query_row(
            "SELECT COUNT(*), COALESCE(SUM(cash_amount),0), COALESCE(SUM(card_amount),0), COALESCE(SUM(credit_amount),0)
               FROM refunds WHERE shift_id = ?1",
            [shift_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let debt = |m: &str| -> rusqlite::Result<Money> {
            c.query_row(
                "SELECT COALESCE(SUM(-amount),0) FROM customer_ledger WHERE shift_id = ?1 AND kind = 'payment' AND method = ?2",
                rusqlite::params![shift_id, m],
                |r| r.get(0),
            )
        };
        let sup = |m: &str| -> rusqlite::Result<Money> {
            c.query_row(
                "SELECT COALESCE(SUM(-amount),0) FROM supplier_ledger WHERE shift_id = ?1 AND kind = 'payment' AND method = ?2",
                rusqlite::params![shift_id, m],
                |r| r.get(0),
            )
        };
        let (debt_cash, debt_card, supplier_cash, supplier_bank) = (debt("cash")?, debt("card")?, sup("cash")?, sup("bank")?);

        let tax = {
            let mut st = c.prepare(
                "SELECT i.tax_rate_bp,
                        i.line_total - COALESCE((SELECT SUM(amount) FROM refund_items WHERE sale_item_id = i.id), 0)
                   FROM sale_items i JOIN sales s ON s.id = i.sale_id
                  WHERE s.shift_id = ?1 AND s.status <> 'voided'",
            )?;
            let items: Vec<(i64, i64)> = st.query_map([shift_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            crate::tax::group_rows(items)
        };

        let cash_sales = cash_in - change;
        let expected = stored_expected.filter(|_| closed).unwrap_or(opening_cash + cash_sales - refunds_cash + debt_cash - supplier_cash);
        Ok(ZReport {
            shift_id,
            shop_name: self.get_setting("shop_name")?,
            currency: self.get_setting("currency")?,
            opened_at,
            closed_at,
            closed,
            sales_count,
            sales_total,
            cash_sales,
            card_sales,
            credit_sales,
            refunds_count,
            refunds_cash,
            refunds_card,
            refunds_credit,
            tax,
            debt_cash,
            debt_card,
            supplier_cash,
            supplier_bank,
            opening_cash,
            expected_cash: expected,
            counted_cash: if closed { counted } else { None },
        })
    }
}
