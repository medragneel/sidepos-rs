//! TVA (VAT) for tax-inclusive prices.
//!
//! Shelf prices already contain the tax, so turning TVA on never changes what a customer pays. For each
//! sold line the tax is extracted from the amount charged (after any discount) and rounded half up per
//! line; receipts and the TVA report both sum those per-line figures, so they always agree. The rate is
//! copied onto the sale line at checkout, so later changes never rewrite history.

use crate::csvio::{check_date, Cell, CsvFormat, Out};
use crate::users::Permission;
use crate::{Database, Error, Result};
use rusqlite::params;
use std::collections::BTreeMap;

/// Standard Algerian rate, used until the owner picks another default.
pub const DEFAULT_RATE_BP: i64 = 1900;
pub const MAX_RATE_BP: i64 = 10_000;

/// The tax contained in a tax-inclusive amount, rounded half up. `rate_bp` is in basis points (1900 = 19%).
pub fn tax_in(gross: i64, rate_bp: i64) -> i64 {
    if gross <= 0 || rate_bp <= 0 {
        return 0;
    }
    let d = 10_000 + rate_bp;
    let ht = (gross * 10_000 * 2 + d) / (2 * d);
    gross - ht
}

/// One VAT rate: what was sold at it (tax-inclusive), and how that splits into base and tax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxRow {
    pub rate_bp: i64,
    pub base_ht: i64,
    pub tax: i64,
    pub ttc: i64,
}

/// "19" for 1900, "9.5" for 950.
pub fn rate_label(rate_bp: i64) -> String {
    if rate_bp % 100 == 0 { format!("{}", rate_bp / 100) } else { format!("{}.{:02}", rate_bp / 100, rate_bp % 100).trim_end_matches('0').to_string() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaxSettings {
    pub enabled: bool,
    pub default_bp: i64,
}

/// Reads the tax settings through an open transaction, so checkout sees one consistent value.
pub(crate) fn settings_in(tx: &rusqlite::Transaction) -> TaxSettings {
    let get = |k: &str| -> String { tx.query_row("SELECT value FROM settings WHERE key = ?1", [k], |r| r.get(0)).unwrap_or_default() };
    TaxSettings { enabled: get("tax_enabled") == "1", default_bp: get("tax_default_bp").parse().unwrap_or(DEFAULT_RATE_BP) }
}

/// Groups `(rate, tax-inclusive amount)` pairs per rate, highest rate first. Tax is computed per pair.
pub(crate) fn group_rows(items: impl IntoIterator<Item = (i64, i64)>) -> Vec<TaxRow> {
    let mut by: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    for (rate, ttc) in items {
        let e = by.entry(rate).or_default();
        e.0 += ttc;
        e.1 += tax_in(ttc, rate);
    }
    by.into_iter().rev().map(|(rate_bp, (ttc, tax))| TaxRow { rate_bp, base_ht: ttc - tax, tax, ttc }).collect()
}

impl Database {
    pub fn tax_settings(&self) -> Result<TaxSettings> {
        let default_bp = self.get_setting("tax_default_bp")?.parse().unwrap_or(DEFAULT_RATE_BP);
        Ok(TaxSettings { enabled: self.get_setting("tax_enabled")? == "1", default_bp })
    }

    /// Turns TVA on/off and sets the default rate. Needs the settings permission.
    pub fn set_tax_settings(&mut self, enabled: bool, default_bp: i64) -> Result<()> {
        self.require(Permission::ManageSettings, "changing tax settings")?;
        if !(0..=MAX_RATE_BP).contains(&default_bp) {
            return Err(Error::Invalid("the TVA rate must be between 0% and 100%".into()));
        }
        let tx = self.conn.transaction()?;
        for (k, v) in [("tax_enabled", if enabled { "1".to_string() } else { "0".to_string() }), ("tax_default_bp", default_bp.to_string())] {
            tx.execute("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [k, &v])?;
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('tax_settings_changed', ?1)",
            [format!("enabled={enabled} default_bp={default_bp}")],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// A product's own rate, or `None` to follow the shop default.
    pub fn set_product_tax_rate(&mut self, product_id: i64, rate_bp: Option<i64>) -> Result<()> {
        self.require(Permission::ManageProducts, "managing products")?;
        if let Some(r) = rate_bp {
            if !(0..=MAX_RATE_BP).contains(&r) {
                return Err(Error::Invalid("the TVA rate must be between 0% and 100%".into()));
            }
        }
        let tx = self.conn.transaction()?;
        let n = tx.execute("UPDATE products SET tax_rate_bp = ?1 WHERE id = ?2", params![rate_bp, product_id])?;
        if n == 0 {
            return Err(Error::NotFound(format!("product {product_id}")));
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('product_tax_rate_set', ?1)",
            [format!("product={product_id} rate_bp={}", rate_bp.map(|r| r.to_string()).unwrap_or_else(|| "default".into()))],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// TVA per rate for sales dated between two local days (inclusive), net of refunds. Fully refunded
    /// sales are excluded, partly refunded ones count only what was kept. Needs the reports permission.
    pub fn tax_report(&self, from: &str, to: &str) -> Result<Vec<TaxRow>> {
        self.require(Permission::ViewReports, "viewing reports")?;
        check_date(self, from)?;
        check_date(self, to)?;
        let mut st = self.conn.prepare(
            "SELECT i.tax_rate_bp,
                    i.line_total - COALESCE((SELECT SUM(amount) FROM refund_items WHERE sale_item_id = i.id), 0)
             FROM sale_items i JOIN sales s ON s.id = i.sale_id
             WHERE s.status = 'completed' AND date(s.created_at, 'localtime') BETWEEN ?1 AND ?2",
        )?;
        let rows = st.query_map([from, to], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        let items: Vec<(i64, i64)> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(group_rows(items))
    }

    /// Accountant's TVA summary: one row per rate plus a total.
    pub fn export_tax_csv(&self, from: &str, to: &str, fmt: CsvFormat) -> Result<Vec<u8>> {
        self.require(Permission::ViewReports, "exporting reports")?;
        let rows = self.tax_report(from, to)?;
        let mut o = Out::new(fmt, &["rate_percent", "base_ht", "tva", "total_ttc"])?;
        let (mut b, mut t, mut g) = (0, 0, 0);
        for r in &rows {
            o.row(vec![Cell::Text(rate_label(r.rate_bp)), Cell::Money(r.base_ht), Cell::Money(r.tax), Cell::Money(r.ttc)])?;
            b += r.base_ht;
            t += r.tax;
            g += r.ttc;
        }
        o.row(vec![Cell::Text("TOTAL".into()), Cell::Money(b), Cell::Money(t), Cell::Money(g)])?;
        o.finish()
    }
}
