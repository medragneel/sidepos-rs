//! CSV export (for accountants) and bulk product import.
//!
//! Export is Excel-friendly: UTF-8 with BOM, optional French-locale style (`;` and decimal comma),
//! and text cells that could be run as spreadsheet formulas are neutralised.
//!
//! Import is forgiving about the file (delimiter, encoding, French/English headers, decimal comma)
//! but strict about the data: ambiguous numbers are rejected rather than guessed, and the preview
//! and the real import run the exact same code (the preview just rolls back).

use crate::reports::Grain;
use crate::users::Permission;
use crate::{Database, Error, Result};
use rusqlite::params;
use std::collections::HashMap;

const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;

/// Example file offered to users (French-Excel style). Kept here so a test proves it imports.
pub const PRODUCT_IMPORT_TEMPLATE: &str = "sku;name;price;cost;stock;barcode;low_stock_threshold;category;brand;weight;tva\r\n\
CAFE-250;Café moulu 250g;450,00;300,00;24;6130000000011;5;Café et thé;Taj;250 g;19\r\n\
THE-100;Thé vert 100g;280;180;12;;3;Café et thé;Taj;100 g;9\r\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CsvFormat {
    pub delimiter: u8,
    /// Write amounts as `12,50` instead of `12.50` (needed for French-locale Excel).
    pub decimal_comma: bool,
}

impl CsvFormat {
    /// `,` delimiter and `.` decimals: for other software and English-locale Excel.
    pub const STANDARD: CsvFormat = CsvFormat { delimiter: b',', decimal_comma: false };
    /// `;` delimiter and `,` decimals: opens correctly in French/Algerian-locale Excel.
    pub const EXCEL_FR: CsvFormat = CsvFormat { delimiter: b';', decimal_comma: true };
}

// ---------------------------------------------------------------- writing

pub(crate) enum Cell {
    Text(String),
    Money(i64),
    Int(i64),
}

pub(crate) struct Out {
    w: csv::Writer<Vec<u8>>,
    fmt: CsvFormat,
}

/// Cells starting with these are treated as formulas by spreadsheets ("CSV injection").
fn safe_text(s: &str) -> String {
    match s.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r') => format!("'{s}"),
        _ => s.to_string(),
    }
}

fn fmt_money(m: i64, decimal_comma: bool) -> String {
    let s = format!("{}{}.{:02}", if m < 0 { "-" } else { "" }, m.abs() / 100, m.abs() % 100);
    if decimal_comma { s.replace('.', ",") } else { s }
}

impl Out {
    pub(crate) fn new(fmt: CsvFormat, header: &[&str]) -> Result<Out> {
        // BOM first: without it Excel shows accents and Arabic as garbage.
        let w = csv::WriterBuilder::new()
            .delimiter(fmt.delimiter)
            .terminator(csv::Terminator::CRLF)
            .from_writer(vec![0xEF, 0xBB, 0xBF]);
        let mut o = Out { w, fmt };
        o.w.write_record(header).map_err(csv_err)?;
        Ok(o)
    }
    pub(crate) fn row(&mut self, cells: Vec<Cell>) -> Result<()> {
        let rec: Vec<String> = cells
            .into_iter()
            .map(|c| match c {
                Cell::Text(t) => safe_text(&t),
                Cell::Money(m) => fmt_money(m, self.fmt.decimal_comma),
                Cell::Int(i) => i.to_string(),
            })
            .collect();
        self.w.write_record(&rec).map_err(csv_err)
    }
    pub(crate) fn finish(self) -> Result<Vec<u8>> {
        self.w.into_inner().map_err(|e| Error::Invalid(format!("csv error: {e}")))
    }
}

fn csv_err(e: csv::Error) -> Error {
    Error::Invalid(format!("csv error: {e}"))
}

pub(crate) fn check_date(db: &Database, d: &str) -> Result<()> {
    let ok: bool = db.conn.query_row("SELECT date(?1) = ?1", [d], |r| r.get(0)).unwrap_or(false);
    if ok { Ok(()) } else { Err(Error::Invalid(format!("'{d}' is not a valid date (use YYYY-MM-DD)"))) }
}

impl Database {
    /// All products, in the same layout the importer reads (so export -> edit -> import works).
    pub fn export_products_csv(&self, fmt: CsvFormat) -> Result<Vec<u8>> {
        self.require(Permission::ManageProducts, "exporting products")?;
        let mut o = Out::new(fmt, &["sku", "barcode", "name", "price", "cost", "stock", "low_stock_threshold", "active", "category", "brand", "weight", "tva"])?;
        let mut st = self.conn.prepare(
            "SELECT p.sku, COALESCE(p.barcode,''), p.name, p.price, p.cost, p.stock, p.low_stock_threshold, p.active, COALESCE(c.name,''), p.brand, p.weight, p.tax_rate_bp
             FROM products p LEFT JOIN categories c ON c.id = p.category_id ORDER BY p.name, p.sku",
        )?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?, r.get::<_, i64>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?, r.get::<_, String>(8)?, r.get::<_, String>(9)?, r.get::<_, String>(10)?, r.get::<_, Option<i64>>(11)?))
        })?;
        for r in rows {
            let (sku, bc, name, price, cost, stock, low, active, category, brand, weight, tva) = r?;
            o.row(vec![Cell::Text(sku), Cell::Text(bc), Cell::Text(name), Cell::Money(price), Cell::Money(cost),
                       Cell::Int(stock), Cell::Int(low), Cell::Text(if active != 0 { "yes" } else { "no" }.into()), Cell::Text(category),
                       Cell::Text(brand), Cell::Text(weight), Cell::Text(rate_cell(tva))])?;
        }
        o.finish()
    }

    /// One row per sale between two local dates (inclusive), refunded sales included and marked.
    pub fn export_sales_csv(&self, from: &str, to: &str, fmt: CsvFormat) -> Result<Vec<u8>> {
        self.require(Permission::ViewReports, "exporting sales")?;
        check_date(self, from)?;
        check_date(self, to)?;
        let mut o = Out::new(fmt, &["date", "time", "receipt", "status", "cashier", "total", "cash", "card", "credit", "profit", "refunded"])?;
        let mut st = self.conn.prepare(
            "SELECT strftime('%Y-%m-%d', s.created_at, 'localtime'), strftime('%H:%M:%S', s.created_at, 'localtime'),
                    s.receipt_no, s.status, COALESCE(u.name, ''), s.total,
                    (SELECT COALESCE(SUM(amount),0) FROM payments WHERE sale_id = s.id AND method = 'cash') - s.change_given,
                    (SELECT COALESCE(SUM(amount),0) FROM payments WHERE sale_id = s.id AND method = 'card'),
                    s.credit,
                    (SELECT COALESCE(SUM(line_total - unit_cost * qty),0) FROM sale_items WHERE sale_id = s.id),
                    COALESCE((SELECT SUM(cash_amount + card_amount) FROM refunds WHERE sale_id = s.id), 0)
             FROM sales s LEFT JOIN users u ON u.id = s.user_id
             WHERE date(s.created_at, 'localtime') BETWEEN ?1 AND ?2 ORDER BY s.id",
        )?;
        let rows = st.query_map([from, to], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?,
                r.get::<_, String>(4)?, r.get::<_, i64>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?, r.get::<_, i64>(9)?, r.get::<_, i64>(10)?))
        })?;
        for r in rows {
            let (d, t, rc, status, cashier, total, cash, card, credit, profit, refunded) = r?;
            o.row(vec![Cell::Text(d), Cell::Text(t), Cell::Text(rc), Cell::Text(status), Cell::Text(cashier),
                       Cell::Money(total), Cell::Money(cash), Cell::Money(card), Cell::Money(credit), Cell::Money(profit), Cell::Money(refunded)])?;
        }
        o.finish()
    }

    /// The audit trail between two local dates (inclusive), oldest first.
    pub fn export_audit_csv(&self, from: &str, to: &str, fmt: CsvFormat) -> Result<Vec<u8>> {
        self.require(Permission::ViewAudit, "exporting the audit log")?;
        check_date(self, from)?;
        check_date(self, to)?;
        let mut o = Out::new(fmt, &["date", "time", "user", "action", "detail"])?;
        let mut st = self.conn.prepare(
            "SELECT strftime('%Y-%m-%d', a.created_at, 'localtime'), strftime('%H:%M:%S', a.created_at, 'localtime'),
                    COALESCE(u.name, ''), a.action, a.detail
             FROM audit_log a LEFT JOIN users u ON u.id = a.actor_id
             WHERE date(a.created_at, 'localtime') BETWEEN ?1 AND ?2 ORDER BY a.id",
        )?;
        let rows = st.query_map([from, to], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
        })?;
        for r in rows {
            let (d, t, u, a, detail) = r?;
            o.row(vec![Cell::Text(d), Cell::Text(t), Cell::Text(u), Cell::Text(a), Cell::Text(detail)])?;
        }
        o.finish()
    }

    /// One row per sold line (what was sold, at what price and cost) between two local dates.
    pub fn export_sale_lines_csv(&self, from: &str, to: &str, fmt: CsvFormat) -> Result<Vec<u8>> {
        self.require(Permission::ViewReports, "exporting sales")?;
        check_date(self, from)?;
        check_date(self, to)?;
        let mut o = Out::new(fmt, &["date", "time", "receipt", "status", "product", "qty", "unit_price", "discount", "line_total", "unit_cost", "line_profit"])?;
        let mut st = self.conn.prepare(
            "SELECT strftime('%Y-%m-%d', s.created_at, 'localtime'), strftime('%H:%M:%S', s.created_at, 'localtime'),
                    s.receipt_no, s.status, i.name, i.qty, i.unit_price, i.discount, i.line_total, i.unit_cost,
                    i.line_total - i.unit_cost * i.qty
             FROM sale_items i JOIN sales s ON s.id = i.sale_id
             WHERE date(s.created_at, 'localtime') BETWEEN ?1 AND ?2 ORDER BY s.id, i.id",
        )?;
        let rows = st.query_map([from, to], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?,
                r.get::<_, String>(4)?, r.get::<_, i64>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?, r.get::<_, i64>(9)?, r.get::<_, i64>(10)?))
        })?;
        for r in rows {
            let (d, t, rc, status, name, qty, up, disc, lt, uc, lp) = r?;
            o.row(vec![Cell::Text(d), Cell::Text(t), Cell::Text(rc), Cell::Text(status), Cell::Text(name), Cell::Int(qty),
                       Cell::Money(up), Cell::Money(disc), Cell::Money(lt), Cell::Money(uc), Cell::Money(lp)])?;
        }
        o.finish()
    }

    /// The daily or monthly totals table from the Reports screen.
    pub fn export_summary_csv(&self, grain: Grain, fmt: CsvFormat) -> Result<Vec<u8>> {
        let rows = self.period_report(grain, 100_000)?; // checks ViewReports
        let mut o = Out::new(fmt, &["period", "sales", "revenue", "profit", "cash", "card", "credit", "refunded"])?;
        for r in rows {
            o.row(vec![Cell::Text(r.period), Cell::Int(r.sales), Cell::Money(r.revenue), Cell::Money(r.profit),
                       Cell::Money(r.cash), Cell::Money(r.card), Cell::Money(r.credit), Cell::Money(r.refunded)])?;
        }
        o.finish()
    }
}

// ---------------------------------------------------------------- number parsing

/// Parses an amount into minor units (x100). Accepts `1250`, `1250.50`, `1250,5`, `1 250,50`,
/// `1.250,50`, `1,250.50` and a trailing DA/DZD. Rejects negatives, more than 2 decimals and
/// ambiguous values such as `1,250` (could be 1250 or 1.25).
pub fn parse_amount(input: &str) -> std::result::Result<i64, String> {
    let mut t: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = t.to_lowercase();
    for suffix in ["dzd", "da"] {
        if lower.ends_with(suffix) {
            t.truncate(t.len() - suffix.len());
            break;
        }
    }
    if t.is_empty() {
        return Err("empty".into());
    }
    if t.starts_with('-') {
        return Err(format!("'{input}' is negative"));
    }
    if !t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return Err(format!("'{input}' is not a number"));
    }
    let (dots, commas) = (t.matches('.').count(), t.matches(',').count());
    let (int_part, frac_part): (String, String) = if dots > 0 && commas > 0 {
        // Both present: the one that appears last is the decimal separator.
        let dec = if t.rfind('.') > t.rfind(',') { '.' } else { ',' };
        let thousands = if dec == '.' { ',' } else { '.' };
        let (l, r) = t.rsplit_once(dec).unwrap();
        if r.contains(thousands) || l.matches(dec).count() > 0 || !valid_groups(l, thousands) {
            return Err(format!("'{input}' is not a valid number"));
        }
        (l.replace(thousands, ""), r.to_string())
    } else if dots + commas > 1 {
        // Same separator repeated: it can only be a thousands separator (1.250.000).
        let sep = if dots > 0 { '.' } else { ',' };
        if !valid_groups(&t, sep) {
            return Err(format!("'{input}' is not a valid number"));
        }
        (t.replace(sep, ""), String::new())
    } else if dots + commas == 1 {
        let sep = if dots == 1 { '.' } else { ',' };
        let (l, r) = t.split_once(sep).unwrap();
        match r.len() {
            0 => (l.to_string(), String::new()),
            1 | 2 => (l.to_string(), r.to_string()),
            3 => return Err(format!("'{input}' is ambiguous (thousands or decimals?): write {l}{r} or {l}{sep}00")),
            _ => return Err(format!("'{input}' has too many decimals (max 2)")),
        }
    } else {
        (t.clone(), String::new())
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return Err(format!("'{input}' is not a number"));
    }
    let whole: i64 = if int_part.is_empty() { 0 } else { int_part.parse().map_err(|_| format!("'{input}' is too large"))? };
    let frac: i64 = format!("{:0<2}", frac_part).parse().unwrap_or(0);
    whole.checked_mul(100).and_then(|w| w.checked_add(frac)).ok_or_else(|| format!("'{input}' is too large"))
}

/// `1.250.000` style: first group 1-3 digits, every later group exactly 3 digits.
fn valid_groups(s: &str, sep: char) -> bool {
    let mut parts = s.split(sep);
    let first_ok = parts.next().map(|p| (1..=3).contains(&p.len())).unwrap_or(false);
    first_ok && parts.all(|p| p.len() == 3)
}

fn parse_whole(input: &str) -> std::result::Result<i64, String> {
    let m = parse_amount(input)?;
    if m % 100 != 0 {
        return Err(format!("'{input}' must be a whole number"));
    }
    Ok(m / 100)
}

// ---------------------------------------------------------------- reading

fn normalize_header(h: &str) -> String {
    h.trim_start_matches('\u{feff}')
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'à' | 'â' | 'ä' => 'a',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .filter(|c| c.is_alphanumeric())
        .collect()
}

const ALIASES: &[(&str, &[&str])] = &[
    ("sku", &["sku", "ref", "reference", "itemcode", "codearticle"]),
    ("barcode", &["barcode", "ean", "upc", "gtin", "codebarre", "codebarres", "codeabarres"]),
    ("name", &["name", "nom", "designation", "produit", "product", "libelle", "article"]),
    ("price", &["price", "prix", "prixvente", "prixdevente", "sellingprice", "saleprice", "pv"]),
    ("cost", &["cost", "cout", "costprice", "prixachat", "prixdachat", "purchaseprice", "pa"]),
    ("stock", &["stock", "qty", "quantity", "quantite", "qte"]),
    ("category", &["category", "categorie", "famille", "rayon", "groupe", "type"]),
    ("brand", &["brand", "marque", "fabricant", "manufacturer"]),
    ("weight", &["weight", "poids", "contenance", "volume", "netweight", "poidsnet", "size", "format"]),
    ("tva", &["tva", "vat", "tax", "taxrate", "tauxtva", "taux", "tauxdetva"]),
    ("low", &["lowstockthreshold", "lowstock", "threshold", "seuil", "seuilalerte", "minstock", "stockmin"]),
];

/// A TVA cell: `19`, `9`, `0`, `19%`, `9,5`, or `default` (follow the shop rate). Returns basis points.
fn parse_rate(text: &str) -> std::result::Result<Option<i64>, String> {
    let t = text.trim().trim_end_matches('%').trim().to_lowercase();
    if ["default", "defaut", "défaut", "par défaut", "par defaut", "افتراضي"].contains(&t.as_str()) {
        return Ok(None);
    }
    let v: f64 = t.replace(',', ".").parse().map_err(|_| format!("'{text}' is not a TVA rate"))?;
    let bp = (v * 100.0).round() as i64;
    if !v.is_finite() || !(0..=crate::tax::MAX_RATE_BP).contains(&bp) {
        return Err("the TVA rate must be between 0% and 100%".into());
    }
    Ok(Some(bp))
}

/// How a product's rate is written in the export: `19`, `9,5`-style numbers, or `default`.
fn rate_cell(bp: Option<i64>) -> String {
    match bp {
        None => "default".into(),
        Some(b) if b % 100 == 0 => (b / 100).to_string(),
        Some(b) => format!("{}.{:02}", b / 100, b % 100).trim_end_matches('0').to_string(),
    }
}

/// Windows-1252 is what French-locale Excel writes for "CSV (comma delimited)".
fn decode_cp1252(bytes: &[u8]) -> String {
    const HI: [char; 32] = [
        '€', '?', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '?', 'Ž', '?',
        '?', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '?', 'ž', 'Ÿ',
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => HI[(b - 0x80) as usize],
            b => b as char,
        })
        .collect()
}

fn detect_delimiter(text: &str) -> u8 {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let (mut in_q, mut semi, mut comma, mut tab) = (false, 0, 0, 0);
    for c in line.chars() {
        match c {
            '"' => in_q = !in_q,
            ';' if !in_q => semi += 1,
            ',' if !in_q => comma += 1,
            '\t' if !in_q => tab += 1,
            _ => {}
        }
    }
    if semi > comma && semi >= tab {
        b';'
    } else if tab > comma {
        b'\t'
    } else {
        b','
    }
}

#[derive(Debug, Clone, Default)]
struct Cols {
    sku: usize,
    name: usize,
    price: usize,
    barcode: Option<usize>,
    cost: Option<usize>,
    stock: Option<usize>,
    low: Option<usize>,
    category: Option<usize>,
    brand: Option<usize>,
    weight: Option<usize>,
    tva: Option<usize>,
}

#[derive(Debug, Clone)]
struct ParsedRow {
    sku: String,
    barcode: Option<String>,
    name: String,
    price: i64,
    cost: Option<i64>,
    stock: Option<i64>,
    low: Option<i64>,
    category: Option<String>,
    brand: Option<String>,
    weight: Option<String>,
    /// `None` = column absent or cell blank (leave as is); `Some(None)` = follow the shop default.
    tva: Option<Option<i64>>,
}

enum Parsed {
    Row { line: usize, row: ParsedRow },
    Bad { line: usize, sku: String, name: String, msg: String },
}

struct ParsedFile {
    rows: Vec<Parsed>,
    ignored_columns: Vec<String>,
    assumed_windows_1252: bool,
}

fn parse_product_file(data: &[u8]) -> Result<ParsedFile> {
    if data.len() > MAX_FILE_BYTES {
        return Err(Error::Invalid("file is larger than 20 MB".into()));
    }
    let (text, cp1252) = match std::str::from_utf8(data) {
        Ok(s) => (s.trim_start_matches('\u{feff}').to_string(), false),
        Err(_) => (decode_cp1252(data), true),
    };
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(detect_delimiter(&text))
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(text.as_bytes());
    let headers: Vec<String> = rdr.headers().map_err(csv_err)?.iter().map(|h| h.to_string()).collect();
    let norm: Vec<String> = headers.iter().map(|h| normalize_header(h)).collect();

    let find = |field: &str| -> Option<usize> {
        let names = ALIASES.iter().find(|(f, _)| *f == field).unwrap().1;
        norm.iter().position(|h| names.contains(&h.as_str()))
    };
    let (sku, name, price) = (find("sku"), find("name"), find("price"));
    let mut missing = vec![];
    if sku.is_none() { missing.push("sku (or ref, reference)"); }
    if name.is_none() { missing.push("name (or nom, designation)"); }
    if price.is_none() { missing.push("price (or prix, prix_vente)"); }
    if !missing.is_empty() {
        return Err(Error::Invalid(format!(
            "missing required column(s): {}. Columns found: {}",
            missing.join(", "),
            headers.join(", ")
        )));
    }
    let cols = Cols { sku: sku.unwrap(), name: name.unwrap(), price: price.unwrap(), barcode: find("barcode"), cost: find("cost"), stock: find("stock"), low: find("low"), category: find("category"), brand: find("brand"), weight: find("weight"), tva: find("tva") };
    let used: Vec<usize> = [Some(cols.sku), Some(cols.name), Some(cols.price), cols.barcode, cols.cost, cols.stock, cols.low, cols.category, cols.brand, cols.weight, cols.tva].into_iter().flatten().collect();
    let ignored_columns = headers.iter().enumerate().filter(|(i, _)| !used.contains(i)).map(|(_, h)| h.clone()).collect();

    let mut rows = vec![];
    for rec in rdr.records() {
        let rec = match rec {
            Ok(r) => r,
            Err(e) => {
                let line = e.position().map(|p| p.line() as usize).unwrap_or(0);
                rows.push(Parsed::Bad { line, sku: String::new(), name: String::new(), msg: format!("unreadable row: {e}") });
                continue;
            }
        };
        if rec.iter().all(|c| c.is_empty()) {
            continue;
        }
        let line = rec.position().map(|p| p.line() as usize).unwrap_or(0);
        let cell = |i: usize| rec.get(i).unwrap_or("").to_string();
        let (sku_v, name_v) = (cell(cols.sku), cell(cols.name));
        let bad = |msg: String| Parsed::Bad { line, sku: sku_v.clone(), name: name_v.clone(), msg };
        if sku_v.is_empty() { rows.push(bad("SKU is empty".into())); continue; }
        if name_v.is_empty() { rows.push(bad("name is empty".into())); continue; }
        let price = match parse_amount(&cell(cols.price)) {
            Ok(p) => p,
            Err(e) => { rows.push(bad(format!("price: {e}"))); continue; }
        };
        // Optional numeric columns: blank = "not provided", anything else must parse.
        let opt = |idx: Option<usize>, whole: bool, label: &str| -> std::result::Result<Option<i64>, String> {
            let Some(i) = idx else { return Ok(None) };
            let v = cell(i);
            if v.is_empty() { return Ok(None); }
            (if whole { parse_whole(&v) } else { parse_amount(&v) }).map(Some).map_err(|e| format!("{label}: {e}"))
        };
        let (cost, stock, low) = match (opt(cols.cost, false, "cost"), opt(cols.stock, true, "stock"), opt(cols.low, true, "low stock")) {
            (Ok(c), Ok(s), Ok(l)) => (c, s, l),
            (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => { rows.push(bad(e)); continue; }
        };
        let barcode = cols.barcode.map(cell).filter(|b| !b.is_empty());
        let category = cols.category.map(cell).filter(|c| !c.is_empty());
        if let Some(c) = &category {
            if let Err(e) = crate::categories::clean_name(c) { rows.push(bad(format!("category: {e}"))); continue; }
        }
        let brand = cols.brand.map(cell).filter(|c| !c.is_empty());
        let weight = cols.weight.map(cell).filter(|c| !c.is_empty());
        if brand.as_deref().is_some_and(|b| b.chars().count() > 60) { rows.push(bad("brand: at most 60 characters".into())); continue; }
        if weight.as_deref().is_some_and(|w| w.chars().count() > 30) { rows.push(bad("weight: at most 30 characters".into())); continue; }
        let tva = match cols.tva.map(cell).filter(|c| !c.is_empty()).map(|c| parse_rate(&c)).transpose() {
            Ok(t) => t,
            Err(e) => { rows.push(bad(format!("tva: {e}"))); continue; }
        };
        rows.push(Parsed::Row { line, row: ParsedRow { sku: sku_v.clone(), barcode, name: name_v.clone(), price, cost, stock, low, category, brand, weight, tva } });
    }
    Ok(ParsedFile { rows, ignored_columns, assumed_windows_1252: cp1252 })
}

// ---------------------------------------------------------------- importing

#[derive(Debug, Clone, Copy, Default)]
pub struct ImportOptions {
    /// For products that already exist: also set their stock to the file's value (recorded as an
    /// adjustment). Off by default so re-importing a price list never overwrites live stock.
    pub update_existing_stock: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowAction {
    Add,
    Update,
    Unchanged,
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportRow {
    pub line: usize,
    pub sku: String,
    pub name: String,
    pub action: RowAction,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportReport {
    pub rows: Vec<ImportRow>,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub errors: usize,
    pub ignored_columns: Vec<String>,
    pub assumed_windows_1252: bool,
}

fn apply_rows(tx: &mut rusqlite::Transaction, file: &ParsedFile, opts: ImportOptions) -> Result<Vec<ImportRow>> {
    let mut out = Vec::with_capacity(file.rows.len());
    let mut seen: HashMap<String, usize> = HashMap::new();
    for p in &file.rows {
        let (line, r) = match p {
            Parsed::Bad { line, sku, name, msg } => {
                out.push(ImportRow { line: *line, sku: sku.clone(), name: name.clone(), action: RowAction::Error(msg.clone()), warnings: vec![] });
                continue;
            }
            Parsed::Row { line, row } => (*line, row),
        };
        let mk = |action: RowAction, warnings: Vec<String>| ImportRow { line, sku: r.sku.clone(), name: r.name.clone(), action, warnings };
        if let Some(first) = seen.get(&r.sku) {
            out.push(mk(RowAction::Error(format!("duplicate SKU in file (first on line {first})")), vec![]));
            continue;
        }
        seen.insert(r.sku.clone(), line);

        // Each row is all-or-nothing, so a failure never leaves a half-applied product.
        let sp = tx.savepoint()?;
        type Existing = (i64, String, i64, i64, i64, i64, Option<String>, Option<i64>, String, String, Option<i64>);
        let existing: Option<Existing> = sp
            .query_row(
                "SELECT id, name, price, cost, stock, low_stock_threshold, barcode, category_id, brand, weight, tax_rate_bp FROM products WHERE sku = ?1",
                [&r.sku],
                |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?, x.get(6)?, x.get(7)?, x.get(8)?, x.get(9)?, x.get(10)?)),
            )
            .ok();
        if let Some(b) = &r.barcode {
            let owner: Option<(i64, String)> = sp
                .query_row("SELECT id, sku FROM products WHERE barcode = ?1", [b], |x| Ok((x.get(0)?, x.get(1)?)))
                .ok();
            if let Some((oid, osku)) = owner {
                if Some(oid) != existing.as_ref().map(|e| e.0) {
                    out.push(mk(RowAction::Error(format!("barcode {b} already belongs to SKU {osku}")), vec![]));
                    continue; // savepoint dropped = rolled back (nothing was written yet anyway)
                }
            }
        }
        let mut warnings = vec![];
        let action = match existing {
            None => {
                let stock = r.stock.unwrap_or(0);
                let cat = match &r.category { Some(c) => Some(crate::categories::get_or_create(&sp, c)?), None => None };
                sp.execute(
                    "INSERT INTO products (sku, barcode, name, price, cost, stock, low_stock_threshold, category_id, brand, weight, tax_rate_bp) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                    params![r.sku, r.barcode, r.name, r.price, r.cost.unwrap_or(0), stock, r.low.unwrap_or(0), cat, r.brand.clone().unwrap_or_default(), r.weight.clone().unwrap_or_default(), r.tva.flatten()],
                )?;
                if stock != 0 {
                    sp.execute(
                        "INSERT INTO stock_movements (product_id, delta, reason) VALUES (?1, ?2, 'initial')",
                        params![sp.last_insert_rowid(), stock],
                    )?;
                }
                RowAction::Add
            }
            Some((id, old_name, old_price, old_cost, old_stock, old_low, old_bc, old_cat, old_brand, old_weight, old_tva)) => {
                let new_cost = r.cost.unwrap_or(old_cost);
                let new_low = r.low.unwrap_or(old_low);
                let new_bc = r.barcode.clone().or(old_bc.clone());
                let mut changed = old_name != r.name || old_price != r.price || old_cost != new_cost || old_low != new_low || old_bc != new_bc;
                // A blank category cell means "not provided": it never clears an existing category.
                let new_cat = match &r.category { Some(c) => Some(crate::categories::get_or_create(&sp, c)?), None => old_cat };
                changed |= new_cat != old_cat;
                // Blank brand/weight cells are "not provided" too.
                let new_brand = r.brand.clone().unwrap_or(old_brand.clone());
                let new_weight = r.weight.clone().unwrap_or(old_weight.clone());
                changed |= new_brand != old_brand || new_weight != old_weight;
                // Blank TVA cell = not provided; the word `default` clears the product's own rate.
                let new_tva = r.tva.unwrap_or(old_tva);
                changed |= new_tva != old_tva;
                if changed {
                    sp.execute(
                        "UPDATE products SET name=?1, price=?2, cost=?3, low_stock_threshold=?4, barcode=?5, category_id=?6, brand=?7, weight=?8, tax_rate_bp=?9 WHERE id=?10",
                        params![r.name, r.price, new_cost, new_low, new_bc, new_cat, new_brand, new_weight, new_tva, id],
                    )?;
                }
                if let Some(target) = r.stock {
                    if target != old_stock {
                        if opts.update_existing_stock {
                            sp.execute("UPDATE products SET stock = ?1 WHERE id = ?2", params![target, id])?;
                            sp.execute(
                                "INSERT INTO stock_movements (product_id, delta, reason) VALUES (?1, ?2, 'adjustment')",
                                params![id, target - old_stock],
                            )?;
                            changed = true;
                        } else {
                            warnings.push(format!("stock {target} in file ignored (current stock is {old_stock})"));
                        }
                    }
                }
                if changed { RowAction::Update } else { RowAction::Unchanged }
            }
        };
        sp.commit()?;
        out.push(mk(action, warnings));
    }
    Ok(out)
}

fn summarize(rows: Vec<ImportRow>, file: &ParsedFile) -> ImportReport {
    let count = |f: fn(&RowAction) -> bool| rows.iter().filter(|r| f(&r.action)).count();
    ImportReport {
        added: count(|a| *a == RowAction::Add),
        updated: count(|a| *a == RowAction::Update),
        unchanged: count(|a| *a == RowAction::Unchanged),
        errors: count(|a| matches!(a, RowAction::Error(_))),
        ignored_columns: file.ignored_columns.clone(),
        assumed_windows_1252: file.assumed_windows_1252,
        rows,
    }
}

impl Database {
    /// Dry run: reports exactly what `import_products` would do, and changes nothing.
    pub fn preview_product_import(&mut self, data: &[u8], opts: ImportOptions) -> Result<ImportReport> {
        self.require(Permission::ManageProducts, "importing products")?;
        let file = parse_product_file(data)?;
        let mut tx = self.conn.transaction()?;
        let rows = apply_rows(&mut tx, &file, opts)?;
        tx.rollback()?;
        Ok(summarize(rows, &file))
    }

    /// Imports every valid row in one transaction; invalid rows are skipped and listed in the report.
    pub fn import_products(&mut self, data: &[u8], opts: ImportOptions) -> Result<ImportReport> {
        self.require(Permission::ManageProducts, "importing products")?;
        let file = parse_product_file(data)?;
        let mut tx = self.conn.transaction()?;
        let rows = apply_rows(&mut tx, &file, opts)?;
        let report = summarize(rows, &file);
        if report.added + report.updated > 0 {
            tx.execute(
                "INSERT INTO audit_log (action, detail) VALUES ('products_imported', ?1)",
                [format!("added={} updated={} skipped_errors={}", report.added, report.updated, report.errors)],
            )?;
        }
        tx.commit()?;
        Ok(report)
    }
}

impl Database {
    /// Today's date on this computer (`YYYY-MM-DD`), for default report ranges.
    pub fn local_today(&self) -> Result<String> {
        Ok(self.conn.query_row("SELECT date('now','localtime')", [], |r| r.get(0))?)
    }

    /// First day of the current month on this computer.
    pub fn local_month_start(&self) -> Result<String> {
        Ok(self.conn.query_row("SELECT date('now','localtime','start of month')", [], |r| r.get(0))?)
    }

    /// `YYYYMMDD-HHMMSS` in local time, for file names.
    pub fn local_stamp(&self) -> Result<String> {
        Ok(self.conn.query_row("SELECT strftime('%Y%m%d-%H%M%S','now','localtime')", [], |r| r.get(0))?)
    }
}
