//! Product price labels: a Code 128 barcode encoder, a printable HTML sheet (A4 label sheets or a
//! label roll, printed from any browser/driver) and raw ESC/POS bytes for thermal printers.
//! Everything is generated locally; nothing needs the internet.

use crate::model::{Money, Product};
use crate::{Error, Result};

const MAX_COPIES_PER_ITEM: u32 = 500;
const MAX_LABELS: u32 = 2000;

/// One product to print, `copies` times.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelItem {
    pub name: String,
    pub price: Money,
    /// What the barcode encodes: the product barcode, else its SKU.
    pub code: String,
    /// Shown as "Ref" on the label.
    pub sku: String,
    pub category: Option<String>,
    pub brand: String,
    pub weight: String,
    pub copies: u32,
}

impl LabelItem {
    pub fn from_product(p: &Product, category: Option<String>, copies: u32) -> LabelItem {
        let code = p.barcode.clone().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| p.sku.clone());
        LabelItem {
            name: p.name.clone(),
            price: p.price,
            code,
            sku: p.sku.clone(),
            category,
            brand: p.brand.clone(),
            weight: p.weight.clone(),
            copies,
        }
    }
}

/// Size and arrangement of the labels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelLayout {
    pub key: &'static str,
    pub title: &'static str,
    pub cols: u32,
    pub w_mm: f32,
    pub h_mm: f32,
    /// A roll prints one label per page; a sheet fills A4 page after page.
    pub roll: bool,
}

pub const LAYOUTS: &[LabelLayout] = &[
    LabelLayout { key: "a4_3x8", title: "A4 sheet, 3 columns (70 x 37 mm)", cols: 3, w_mm: 70.0, h_mm: 37.0, roll: false },
    LabelLayout { key: "a4_5x13", title: "A4 sheet, 5 columns (38 x 21 mm)", cols: 5, w_mm: 38.0, h_mm: 21.0, roll: false },
    LabelLayout { key: "roll_50x30", title: "Label roll 50 x 30 mm", cols: 1, w_mm: 50.0, h_mm: 30.0, roll: true },
    LabelLayout { key: "roll_40x25", title: "Label roll 40 x 25 mm", cols: 1, w_mm: 40.0, h_mm: 25.0, roll: true },
];

pub fn layout_by_key(key: &str) -> LabelLayout {
    LAYOUTS.iter().copied().find(|l| l.key == key).unwrap_or(LAYOUTS[0])
}

fn total_labels(items: &[LabelItem]) -> Result<u32> {
    let mut total = 0u32;
    for i in items {
        if i.copies == 0 {
            continue;
        }
        if i.copies > MAX_COPIES_PER_ITEM {
            return Err(Error::Invalid("at most 500 copies of one label".into()));
        }
        total += i.copies;
    }
    if total == 0 {
        return Err(Error::Invalid("no labels to print".into()));
    }
    if total > MAX_LABELS {
        return Err(Error::Invalid("at most 2000 labels at once".into()));
    }
    Ok(total)
}

// ---------------------------------------------------------------- Code 128

/// Bar/space widths (6 numbers) for symbols 0..=102, then start A/B/C (103..=105), then stop.
const PATTERNS: [&str; 107] = [
    "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212", "221213",
    "221312", "231212", "112232", "122132", "122231", "113222", "123122", "123221", "223211", "221132",
    "221231", "213212", "223112", "312131", "311222", "321122", "321221", "312212", "322112", "322211",
    "212123", "212321", "232121", "111323", "131123", "131321", "112313", "132113", "132311", "211313",
    "231113", "231311", "112133", "112331", "132131", "113123", "113321", "133121", "313121", "211331",
    "231131", "213113", "213311", "213131", "311123", "311321", "331121", "312113", "312311", "332111",
    "314111", "221411", "431111", "111224", "111422", "121124", "121421", "141122", "141221", "112214",
    "112412", "122114", "122411", "142112", "142211", "241211", "221114", "413111", "241112", "134111",
    "111242", "121142", "121241", "114212", "124112", "124211", "411212", "421112", "421211", "212141",
    "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113", "411311", "113141",
    "114131", "311141", "411131", "211412", "211214", "211232", "2331112",
];

/// The symbol values of `text` including start code and checksum, before the stop symbol.
/// Digits-only text of even length uses the compact set C; anything else uses set B (ASCII).
pub fn code128_values(text: &str) -> Result<Vec<usize>> {
    if text.is_empty() {
        return Err(Error::Invalid("the barcode text is empty".into()));
    }
    if !text.chars().all(|c| (' '..='~').contains(&c)) {
        return Err(Error::Invalid("a barcode can only contain plain letters, digits and symbols".into()));
    }
    let mut v: Vec<usize> = Vec::new();
    let b = text.as_bytes();
    if b.len() >= 4 && b.len() % 2 == 0 && b.iter().all(|c| c.is_ascii_digit()) {
        v.push(105);
        for pair in b.chunks(2) {
            v.push(((pair[0] - b'0') * 10 + (pair[1] - b'0')) as usize);
        }
    } else {
        v.push(104);
        v.extend(b.iter().map(|c| (*c - 32) as usize));
    }
    let sum: usize = v[0] + v.iter().enumerate().skip(1).map(|(i, x)| i * x).sum::<usize>();
    v.push(sum % 103);
    Ok(v)
}

/// The barcode as alternating bar/space module runs, starting with a bar. Includes the stop symbol.
pub fn code128_runs(text: &str) -> Result<Vec<u32>> {
    let mut runs = Vec::new();
    for v in code128_values(text)?.into_iter().chain(std::iter::once(106)) {
        runs.extend(PATTERNS[v].bytes().map(|d| (d - b'0') as u32));
    }
    Ok(runs)
}

// ---------------------------------------------------------------- PDF

/// What is printed around the product on a label.
#[derive(Debug, Clone, Default)]
pub struct LabelStyle {
    pub shop: String,
    pub tagline: String,
    pub currency: String,
    pub lang: Lang,
}

fn price_text(price: Money, currency: &str) -> String {
    let n = format!("{}.{:02}", price / 100, (price % 100).abs());
    if currency.trim().is_empty() { n } else { format!("{n} {}", currency.trim()) }
}

fn weight_word(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "Weight",
        Lang::Fr => "Poids",
        Lang::Ar => "الوزن",
    }
}

fn words(lang: Lang) -> (&'static str, &'static str, &'static str, &'static str) {
    match lang {
        Lang::En => ("Category", "Price", "Ref", "Date"),
        Lang::Fr => ("Catégorie", "Prix", "Réf", "Date"),
        Lang::Ar => ("الفئة", "السعر", "المرجع", "التاريخ"),
    }
}

/// Font size (mm) that makes `text` fit `max_w`, never above `max_em`.
fn fit(text: &str, max_em: f32, max_w: f32, rtl: bool) -> f32 {
    let w1 = Page::text_width(text, 1.0, rtl).max(0.01);
    max_em.min(max_w / (w1 * 1.04))
}

/// Cap height of the font is about 0.73 em: baseline offset that vertically centres text in a band.
fn mid(top: f32, h: f32, em: f32) -> f32 {
    top + h / 2.0 + em * 0.36
}

struct Ctx<'a> {
    page: &'a mut Page,
    ox: f32,
    oy: f32,
    w: f32,
    rtl: bool,
}

impl Ctx<'_> {
    /// Left edge (page coordinates) of an element that starts `xs` from the reading start and is `wd` wide.
    fn px(&self, xs: f32, wd: f32) -> f32 {
        self.ox + if self.rtl { self.w - xs - wd } else { xs }
    }
    /// Text inside the zone [xs, xs+zw]; `end` aligns to the end of the reading direction, `centre` centres.
    fn text(&mut self, s: &str, xs: f32, zw: f32, top: f32, band: f32, em: f32, bold: bool, white: bool, align: i8) {
        let tw = Page::text_width(s, em, self.rtl);
        let off = match align { 0 => 0.0, 1 => (zw - tw) / 2.0, _ => zw - tw };
        let x = self.px(xs + off, tw);
        self.page.text(s, x, mid(self.oy + top, band, em), em, bold, white, self.rtl);
    }
    fn hrule(&mut self, y: f32, pad: f32) {
        self.page.line(self.ox + pad, self.oy + y, self.ox + self.w - pad, self.oy + y, 0.3);
    }
    fn chip(&mut self, label: &str, xs: f32, top: f32, band: f32, em: f32) -> f32 {
        let tw = Page::text_width(label, em, self.rtl);
        let cw = tw + em * 1.0;
        let x = self.px(xs, cw);
        self.page.rounded_fill(x, self.oy + top, cw, band, band * 0.35, 0.0);
        self.page.text(label, x + em * 0.5, mid(self.oy + top, band, em), em, true, true, self.rtl);
        cw
    }
}

use crate::pdf::{self, Page};
use crate::receipt::Lang;

fn draw_label(page: &mut Page, ox: f32, oy: f32, lay: LabelLayout, it: &LabelItem, st: &LabelStyle) {
    let (w, h) = (lay.w_mm, lay.h_mm);
    let rtl = st.lang == Lang::Ar;
    let (w_cat, w_price, w_ref, _) = words(st.lang);
    let mut c = Ctx { page, ox, oy, w, rtl };
    let pad = (h * 0.055).clamp(1.0, 2.0);
    let inner = w - 2.0 * pad;
    c.page.rounded_stroke(ox + 0.2, oy + 0.2, w - 0.4, h - 0.4, 1.8, 0.25);

    let full = h >= 28.0;
    let mut y = pad;
    // header: shop name and tagline
    if full && !(st.shop.trim().is_empty() && st.tagline.trim().is_empty()) {
        let hh = h * 0.15;
        let tag_w = if st.tagline.trim().is_empty() { 0.0 } else { inner * 0.42 };
        let shop_w = inner - tag_w - if tag_w > 0.0 { 2.0 } else { 0.0 };
        if !st.shop.trim().is_empty() {
            let em = fit(&st.shop, hh * 0.72, shop_w, rtl);
            c.text(&st.shop, pad, shop_w, y, hh, em, true, false, 0);
        }
        if tag_w > 0.0 {
            let em = fit(&st.tagline, hh * 0.40, tag_w, rtl);
            c.text(&st.tagline, pad + inner - tag_w, tag_w, y, hh, em, false, false, 2);
        }
        y += hh + 0.6;
        c.hrule(y, pad);
        y += 0.8;
    }
    // footer
    let bottom = h - pad;
    // category chip + ref
    if full {
        let band = h * 0.095;
        let em = band * 0.62;
        let mut used = 0.0;
        if let Some(cat) = it.category.as_deref().filter(|c| !c.trim().is_empty()) {
            let cw = c.chip(&format!("{w_cat} :"), pad, y, band, em);
            let room = inner * 0.62 - cw - 1.0;
            let cem = fit(cat, em * 1.15, room.max(4.0), rtl);
            c.text(cat, pad + cw + 1.0, room.max(4.0), y, band, cem, true, false, 0);
            used = inner * 0.62;
        }
        if !it.sku.trim().is_empty() {
            let rem = (inner - used).max(inner * 0.3);
            let txt = format!("{w_ref} : {}", it.sku);
            let rem_em = fit(&txt, em * 1.1, rem, rtl);
            c.text(&txt, pad + inner - rem, rem, y, band, rem_em, false, false, 2);
        }
        y += band + 0.6;
    }
    // product name
    let name_h = if full { h * 0.16 } else { h * 0.26 };
    // On small labels the weight rides along with the name; when too long, the name is shortened, not the weight.
    let suffix = if !full && !it.weight.trim().is_empty() { it.weight.trim().to_string() } else { String::new() };
    let join = |base: &str, ell: bool| -> String {
        let b = if ell { format!("{base}…") } else { base.to_string() };
        if suffix.is_empty() { b } else if rtl { format!("{suffix} {b}") } else { format!("{b} {suffix}") }
    };
    let mut name = join(&it.name, false);
    let mut nem = fit(&name, name_h * 0.80, inner, rtl);
    let min_em = name_h * 0.42;
    if nem < min_em {
        nem = min_em;
        let mut base = it.name.clone();
        while base.chars().count() > 3 && Page::text_width(&join(&base, true), nem, rtl) * 1.04 > inner {
            base.pop();
        }
        name = join(&base, true);
    }
    c.text(&name, pad, inner, y, name_h, nem, true, false, 0);
    y += name_h + 0.4;
    // brand (start side) and weight (end side), full-size labels only
    let (brand, weight) = (it.brand.trim(), it.weight.trim());
    if full && (!brand.is_empty() || !weight.is_empty()) {
        let bh = h * 0.085;
        let em = bh * 0.70;
        let wtxt = format!("{} : {weight}", weight_word(st.lang));
        let (bw, ww) = match (brand.is_empty(), weight.is_empty()) {
            (false, false) => (inner * 0.52, inner * 0.46),
            (false, true) => (inner, 0.0),
            _ => (0.0, inner),
        };
        if bw > 0.0 {
            c.text(brand, pad, bw, y, bh, fit(brand, em, bw, rtl), true, false, 0);
        }
        if ww > 0.0 {
            c.text(&wtxt, pad + inner - ww, ww, y, bh, fit(&wtxt, em, ww, rtl), false, false, 2);
        }
        y += bh + 0.4;
    }
    // barcode (start side) and price (end side)
    let zone_h = (bottom - y).max(4.0);
    let bc_w = inner * 0.57;
    let code_em = (zone_h * 0.16).clamp(1.6, 3.0);
    if let Ok(runs) = code128_runs(&it.code) {
        let modules: u32 = runs.iter().sum::<u32>() + 20;
        let mw = bc_w / modules as f32;
        let bars_h = zone_h - code_em * 1.5;
        let zx = c.px(pad, bc_w);
        let mut xm = 10.0f32;
        for (i, r) in runs.iter().enumerate() {
            if i % 2 == 0 {
                c.page.fill_rect(zx + xm * mw, oy + y, *r as f32 * mw, bars_h, 0.0);
            }
            xm += *r as f32;
        }
        let cem = fit(&it.code, code_em, bc_w, false);
        let tw = Page::text_width(&it.code, cem, false);
        let x = zx + (bc_w - tw) / 2.0;
        c.page.text(&it.code, x, oy + y + bars_h + code_em * 1.2, cem, false, false, false);
    }
    // vertical rule and price block
    let px0 = pad + bc_w + 1.8;
    let pw = inner - bc_w - 1.8;
    let xr = c.px(pad + bc_w + 0.9, 0.0);
    c.page.line(xr, oy + y, xr, oy + y + zone_h, 0.3);
    let chip_h = (zone_h * 0.30).min(5.5);
    let chip_em = chip_h * 0.62;
    let cw = c.chip(&format!("{w_price} :"), px0, y, chip_h, chip_em);
    let _ = cw;
    let amount = format!("{}.{:02}", it.price / 100, (it.price % 100).abs());
    let pem = fit(&amount, zone_h * 0.50, pw, false);
    c.text(&amount, px0, pw, y + chip_h, zone_h * 0.46, pem, true, false, 2);
    let cur = st.currency.trim();
    if !cur.is_empty() {
        let em = (pem * 0.55).min(zone_h * 0.2);
        c.text(cur, px0, pw, y + chip_h + zone_h * 0.46, zone_h * 0.2, em, true, false, 2);
    }
}

/// A PDF of the labels: A4 pages filled with the grid, or one page per label for a roll.
pub fn labels_pdf(items: &[LabelItem], layout: LabelLayout, style: &LabelStyle) -> Result<Vec<u8>> {
    total_labels(items)?;
    let all: Vec<&LabelItem> = items.iter().flat_map(|i| std::iter::repeat_n(i, i.copies as usize)).collect();
    let mut pages: Vec<Page> = Vec::new();
    if layout.roll {
        for it in all {
            let mut p = Page::new(layout.w_mm, layout.h_mm);
            draw_label(&mut p, 0.0, 0.0, layout, it, style);
            pages.push(p);
        }
    } else {
        let margin = 8.0;
        let cols = layout.cols as usize;
        let rows = (((297.0 - 2.0 * margin) / layout.h_mm).floor() as usize).max(1);
        let left = ((210.0 - cols as f32 * layout.w_mm) / 2.0).max(0.0);
        for chunk in all.chunks(cols * rows) {
            let mut p = Page::new(210.0, 297.0);
            for (i, it) in chunk.iter().enumerate() {
                let (r, c) = (i / cols, i % cols);
                draw_label(&mut p, left + c as f32 * layout.w_mm, margin + r as f32 * layout.h_mm, layout, it, style);
            }
            pages.push(p);
        }
    }
    pdf::write(&pages)
}

impl crate::db::Database {
    /// The tagline typed in the labels panel; when empty, labels use the receipt footer.
    pub fn label_tagline(&self) -> String {
        self.get_setting("label_tagline").unwrap_or_default()
    }

    pub fn set_label_tagline(&mut self, tagline: &str) -> Result<()> {
        self.require(crate::users::Permission::ManageProducts, "managing products")?;
        if tagline.chars().count() > 80 {
            return Err(Error::Invalid("the tagline is too long (80 characters at most)".into()));
        }
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('label_tagline', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [tagline.trim()],
        )?;
        Ok(())
    }

    /// What the label header shows, read from the same settings as the receipt: the shop name,
    /// and the tagline (or, if none was typed, the receipt's footer line).
    pub fn label_header(&self) -> (String, String) {
        let shop = self.get_setting("shop_name").unwrap_or_default();
        let own = self.label_tagline();
        let tag = if own.trim().is_empty() { self.get_setting("receipt_footer").unwrap_or_default() } else { own };
        (shop.trim().to_string(), tag.lines().next().unwrap_or("").trim().to_string())
    }
}

// ---------------------------------------------------------------- thermal printer

fn has_rtl_letters(s: &str) -> bool {
    s.chars().any(|c| ('\u{0590}'..='\u{08FF}').contains(&c))
}

fn cp858_text(s: &str) -> Vec<u8> {
    s.chars().map(crate::receipt::cp858_pub).collect()
}

/// ESC/POS bytes: one label per cut. Names with Arabic letters are drawn as an image so they
/// shape correctly; the barcode uses the printer's own Code 128 generator.
pub fn labels_escpos(items: &[LabelItem], paper_mm: u32, currency: &str) -> Result<Vec<u8>> {
    use crate::receipt::{paper_dots, Row};
    total_labels(items)?;
    let mut b: Vec<u8> = vec![0x1B, 0x40];
    for i in items {
        for _ in 0..i.copies {
            b.extend([0x1B, 0x61, 1]); // centre
            if has_rtl_letters(&i.name) {
                let bm = crate::raster::render(&[Row::Center(i.name.clone())], true, paper_dots(paper_mm))?;
                b.extend(bm.to_escpos());
                b.extend([0x1B, 0x40, 0x1B, 0x61, 1]);
            } else {
                b.extend([0x1B, 0x74, 19, 0x1B, 0x45, 1]); // CP858, bold
                b.extend(cp858_text(&i.name));
                b.extend([b'\n', 0x1B, 0x45, 0]);
            }
            let sub = [i.brand.trim(), i.weight.trim()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join("  ");
            if !sub.is_empty() {
                b.extend([0x1B, 0x74, 19]);
                b.extend(cp858_text(&sub));
                b.push(b'\n');
            }
            b.extend([0x1D, 0x21, 0x11]); // double width and height
            b.extend(cp858_text(&price_text(i.price, currency)));
            b.extend([b'\n', 0x1D, 0x21, 0x00]);
            if code128_values(&i.code).is_ok() {
                let digits = i.code.len() >= 4 && i.code.len() % 2 == 0 && i.code.bytes().all(|c| c.is_ascii_digit());
                let mut data = if digits { b"{C".to_vec() } else { b"{B".to_vec() };
                if digits {
                    data.extend(i.code.as_bytes().chunks(2).map(|p| (p[0] - b'0') * 10 + (p[1] - b'0')));
                } else {
                    data.extend(i.code.as_bytes());
                }
                b.extend([0x1D, 0x68, 60, 0x1D, 0x77, 2, 0x1D, 0x48, 2]); // height, width, text below
                b.extend([0x1D, 0x6B, 73, data.len() as u8]);
                b.extend(data);
                b.push(b'\n');
            }
            b.extend([0x1B, 0x64, 3, 0x1D, 0x56, 0x42, 0]); // feed, partial cut
            b.extend([0x1B, 0x61, 0]);
        }
    }
    Ok(b)
}
