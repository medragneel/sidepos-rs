//! Receipt data + rendering to plain text and ESC/POS bytes. Pure and printer-independent.

use crate::{Database, Error, Result};
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct ReceiptLine {
    pub name: String,
    pub qty: i64,
    pub unit_price: i64,
    pub discount: i64,
    pub line_total: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Receipt {
    pub shop_name: String,
    pub footer: String,
    pub currency: String,
    pub receipt_no: String,
    pub created_at: String,
    pub status: String,
    pub lines: Vec<ReceiptLine>,
    pub payments: Vec<(String, i64)>,
    pub total: i64,
    pub change: i64,
    /// TVA per rate (empty when nothing on the sale carried tax).
    pub tax: Vec<crate::tax::TaxRow>,
    /// Part of the total put on the customer's account, and who the customer is.
    pub credit: i64,
    pub customer: Option<String>,
}

pub(crate) fn money(m: i64) -> String {
    format!("{}{}.{:02}", if m < 0 { "-" } else { "" }, m.abs() / 100, m.abs() % 100)
}

impl Database {
    pub fn get_setting(&self, key: &str) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .unwrap_or_default())
    }

    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.require(crate::users::Permission::ManageSettings, "changing settings")?;
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn get_receipt(&self, sale_id: i64) -> Result<Receipt> {
        let (receipt_no, created_at, status, total, change, credit, customer): (String, String, String, i64, i64, i64, Option<String>) = self
            .conn
            .query_row(
                "SELECT receipt_no, created_at, status, total, change_given, credit,
                        (SELECT name FROM customers WHERE id = sales.customer_id)
                 FROM sales WHERE id = ?1",
                [sale_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .map_err(|_| Error::NotFound(format!("sale {sale_id}")))?;
        let lines = {
            let mut st = self.conn.prepare(
                "SELECT name, qty, unit_price, discount, line_total FROM sale_items WHERE sale_id = ?1 ORDER BY id",
            )?;
            let rows = st.query_map([sale_id], |r| {
                Ok(ReceiptLine { name: r.get(0)?, qty: r.get(1)?, unit_price: r.get(2)?, discount: r.get(3)?, line_total: r.get(4)? })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let payments = {
            let mut st = self.conn.prepare("SELECT method, amount FROM payments WHERE sale_id = ?1 ORDER BY id")?;
            let rows = st.query_map([sale_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let tax = {
            let mut st = self.conn.prepare("SELECT tax_rate_bp, line_total FROM sale_items WHERE sale_id = ?1")?;
            let rows = st.query_map([sale_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
            let items: Vec<(i64, i64)> = rows.collect::<rusqlite::Result<_>>()?;
            crate::tax::group_rows(items)
        };
        Ok(Receipt {
            shop_name: self.get_setting("shop_name")?,
            footer: self.get_setting("receipt_footer")?,
            currency: self.get_setting("currency")?,
            receipt_no, created_at, status, lines, payments, total, change, tax, credit, customer,
        })
    }
}

/// Maps a char to a CP858 byte (the code page selected in `to_escpos`). Unknown chars become '?'.
pub fn cp858_pub(c: char) -> u8 { cp858(c) }

fn cp858(c: char) -> u8 {
    match c {
        ' '..='~' => c as u8,
        'é' => 0x82, 'â' => 0x83, 'à' => 0x85, 'ç' => 0x87, 'ê' => 0x88, 'è' => 0x8A,
        'ï' => 0x8B, 'î' => 0x8C, 'ô' => 0x93, 'ù' => 0x97, 'û' => 0x96, 'É' => 0x90,
        'À' => 0xB7, 'È' => 0xD4, 'Ç' => 0x80, 'ë' => 0x89, 'ü' => 0x81, '€' => 0xD5,
        _ => b'?',
    }
}

fn row(left: &str, right: &str, width: usize) -> String {
    let (l, r) = (left.chars().count(), right.chars().count());
    if l + r + 1 > width {
        let keep = width.saturating_sub(r + 1);
        let cut: String = left.chars().take(keep).collect();
        format!("{cut} {right}")
    } else {
        format!("{left}{}{right}", " ".repeat(width - l - r))
    }
}

/// Receipt language. Arabic is right-to-left and can only be printed as a raster image,
/// because ESC/POS printers have no Arabic shaping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Fr,
    Ar,
}

impl Lang {
    pub fn parse(s: &str) -> Lang {
        match s.trim().to_lowercase().as_str() {
            "fr" => Lang::Fr,
            "ar" => Lang::Ar,
            _ => Lang::En,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
            Lang::Ar => "ar",
        }
    }
    pub fn is_rtl(self) -> bool {
        self == Lang::Ar
    }
    fn total(self) -> &'static str {
        match self { Lang::En => "TOTAL", Lang::Fr => "TOTAL", Lang::Ar => "المجموع" }
    }
    fn change(self) -> &'static str {
        match self { Lang::En => "CHANGE", Lang::Fr => "RENDU", Lang::Ar => "الباقي" }
    }
    fn on_credit(self) -> &'static str {
        match self { Lang::En => "ON CREDIT", Lang::Fr => "À CRÉDIT", Lang::Ar => "على الحساب" }
    }
    fn customer(self) -> &'static str {
        match self { Lang::En => "Customer", Lang::Fr => "Client", Lang::Ar => "الزبون" }
    }
    fn discount(self) -> &'static str {
        match self { Lang::En => "discount", Lang::Fr => "remise", Lang::Ar => "تخفيض" }
    }
    fn total_ht(self) -> &'static str {
        match self { Lang::En | Lang::Fr => "Total HT", Lang::Ar => "المجموع (HT)" }
    }
    fn tva(self) -> &'static str {
        "TVA"
    }
    fn method(self, m: &str) -> String {
        match (self, m) {
            (Lang::Fr, "cash") => "ESPÈCES".into(),
            (Lang::Fr, "card") => "CARTE".into(),
            (Lang::Ar, "cash") => "نقداً".into(),
            (Lang::Ar, "card") => "بطاقة".into(),
            _ => m.to_uppercase(),
        }
    }
    fn status(self, s: &str) -> String {
        match (self, s) {
            (Lang::Fr, "refunded") => "REMBOURSÉ".into(),
            (Lang::Ar, "refunded") => "مسترجع".into(),
            (Lang::Fr, "voided") | (Lang::Fr, "cancelled") => "ANNULÉ".into(),
            (Lang::Ar, "voided") | (Lang::Ar, "cancelled") => "ملغى".into(),
            _ => s.to_uppercase(),
        }
    }
}

/// One printed row, independent of how it is drawn (text, HTML or raster).
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Rule,
    Center(String),
    /// Free text aligned to the reading start (left, or right in Arabic).
    Text(String),
    /// Label and value. Label sits at the reading start, value at the end.
    Pair(String, String),
}

/// Paper size: columns for text mode, dots for raster mode (203 dpi printers).
pub fn paper_cols(mm: u32) -> usize {
    if mm >= 80 { 48 } else { 32 }
}
pub fn paper_dots(mm: u32) -> usize {
    if mm >= 80 { 576 } else { 384 }
}

impl Receipt {
    /// Language-independent structure of the receipt.
    pub fn layout(&self, lang: Lang) -> Vec<Row> {
        let mut o = vec![
            Row::Center(self.shop_name.clone()),
            Row::Center(self.receipt_no.clone()),
            Row::Center(self.created_at.replace('T', " ").chars().take(16).collect()),
            Row::Rule,
        ];
        for l in &self.lines {
            o.push(Row::Text(l.name.clone()));
            let detail = if lang.is_rtl() {
                format!("{} × {}", l.qty, money(l.unit_price))
            } else {
                format!("  {} x {}", l.qty, money(l.unit_price))
            };
            o.push(Row::Pair(detail, money(l.line_total + l.discount)));
            if l.discount > 0 {
                let label = if lang.is_rtl() { lang.discount().to_string() } else { format!("  {}", lang.discount()) };
                o.push(Row::Pair(label, money(-l.discount)));
            }
        }
        o.push(Row::Rule);
        let cur = |m: i64| if self.currency.is_empty() { money(m) } else { format!("{} {}", money(m), self.currency) };
        let tax_total: i64 = self.tax.iter().filter(|t| t.rate_bp > 0).map(|t| t.tax).sum();
        if tax_total > 0 {
            o.push(Row::Pair(lang.total_ht().into(), cur(self.total - tax_total)));
            for t in self.tax.iter().filter(|t| t.rate_bp > 0 && t.tax > 0) {
                o.push(Row::Pair(
                    format!("{} {}%", lang.tva(), crate::tax::rate_label(t.rate_bp)),
                    money(t.tax),
                ));
            }
        }
        o.push(Row::Pair(lang.total().into(), cur(self.total)));
        for (m, a) in &self.payments {
            o.push(Row::Pair(lang.method(m), money(*a)));
        }
        if self.credit > 0 {
            o.push(Row::Pair(lang.on_credit().into(), cur(self.credit)));
            if let Some(c) = &self.customer {
                o.push(Row::Pair(lang.customer().into(), c.clone()));
            }
        }
        if self.change > 0 {
            o.push(Row::Pair(lang.change().into(), cur(self.change)));
        }
        if self.status != "completed" {
            o.push(Row::Center(format!("*** {} ***", lang.status(&self.status))));
        }
        o.push(Row::Rule);
        o.push(Row::Center(self.footer.clone()));
        o
    }

    /// Plain-text receipt, `width` columns (32 for 58 mm paper, 48 for 80 mm).
    pub fn to_text(&self, width: usize) -> String {
        self.to_text_lang(width, Lang::En)
    }

    /// Plain-text receipt in `lang`. Arabic text is returned in logical order and is only
    /// meant for display by something that shapes it (a browser); printers use `to_print_bytes`.
    pub fn to_text_lang(&self, width: usize, lang: Lang) -> String {
        rows_to_text(&self.layout(lang), width)
    }

    /// ESC/POS byte stream: init, CP858, body, feed, partial cut (Latin languages).
    pub fn to_escpos(&self, width: usize) -> Vec<u8> {
        self.to_escpos_lang(width, Lang::En)
    }

    pub fn to_escpos_lang(&self, width: usize, lang: Lang) -> Vec<u8> {
        rows_to_escpos(&self.layout(lang), width)
    }

    /// Bitmap of the receipt (shaped, bidi-aware), `dots` wide.
    pub fn to_bitmap(&self, dots: usize, lang: Lang) -> Result<crate::raster::Bitmap> {
        crate::raster::render(&self.layout(lang), lang.is_rtl(), dots)
    }

    /// Bytes ready to send to the printer: Arabic as a raster image, other languages as text.
    pub fn to_print_bytes(&self, paper_mm: u32, lang: Lang) -> Result<Vec<u8>> {
        rows_to_print_bytes(&self.layout(lang), paper_mm, lang)
    }
}

/// Plain text for a list of rows, `width` columns. Arabic stays in logical order (for display only).
pub fn rows_to_text(rows: &[Row], width: usize) -> String {
    let mut o = String::new();
    for r in rows {
        match r {
            Row::Rule => o += &"-".repeat(width),
            Row::Center(s) => {
                let n = s.chars().count();
                o += &format!("{}{}", " ".repeat(width.saturating_sub(n) / 2), s);
            }
            Row::Text(s) => o += &s.chars().take(width).collect::<String>(),
            Row::Pair(l, v) => o += &row(l, v, width),
        }
        o += "\n";
    }
    o
}

/// ESC/POS byte stream: init, CP858, body, feed, partial cut (Latin languages).
pub fn rows_to_escpos(rows: &[Row], width: usize) -> Vec<u8> {
    let text = rows_to_text(rows, width);
    let mut b: Vec<u8> = vec![0x1B, 0x40, 0x1B, 0x74, 19]; // ESC @ ; ESC t 19 (CP858)
    for line in text.lines() {
        b.extend(line.chars().map(cp858));
        b.push(b'\n');
    }
    b.extend([0x1B, 0x64, 4]); // feed 4 lines
    b.extend([0x1D, 0x56, 0x42, 0]); // GS V B 0: feed + partial cut
    b
}

/// Bytes ready for the printer: Arabic as a raster image, other languages as text.
pub fn rows_to_print_bytes(rows: &[Row], paper_mm: u32, lang: Lang) -> Result<Vec<u8>> {
    if lang == Lang::Ar {
        let mut b = vec![0x1B, 0x40];
        b.extend(crate::raster::render(rows, true, paper_dots(paper_mm))?.to_escpos());
        b.extend([0x1B, 0x64, 4]);
        b.extend([0x1D, 0x56, 0x42, 0]);
        Ok(b)
    } else {
        Ok(rows_to_escpos(rows, paper_cols(paper_mm)))
    }
}

/// Sends raw bytes to a device node (e.g. /dev/usb/lp0, a COM/LPT path, or a TCP-less file).
/// Any path works, including a regular file, which makes it testable without hardware.
pub fn write_raw(path: impl AsRef<Path>, bytes: &[u8]) -> Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(path)?;
    f.write_all(bytes)?;
    f.flush()?;
    Ok(())
}
