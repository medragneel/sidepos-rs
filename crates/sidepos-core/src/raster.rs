//! Receipt rendering to a 1-bit bitmap: bidi reordering (unicode-bidi), Arabic shaping
//! (rustybuzz/HarfBuzz) and glyph rasterisation (ab_glyph) using a bundled font.
//! This is what makes Arabic receipts possible on ESC/POS printers, which cannot shape Arabic.

use crate::receipt::Row;
use crate::{Error, Result};
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use unicode_bidi::BidiInfo;

static FONT: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

const FONT_PX: f32 = 22.0;
const LINE_H: usize = 30;
const RULE_H: usize = 12;

/// 1 bit per pixel, row-major, MSB first, rows padded to whole bytes. 1 = black.
#[derive(Debug, Clone, PartialEq)]
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Bitmap {
    fn new(width: usize, height: usize) -> Self {
        Bitmap { width, height, data: vec![0; width.div_ceil(8) * height] }
    }
    fn bytes_per_row(&self) -> usize {
        self.width.div_ceil(8)
    }
    pub fn get(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.height && self.data[y * self.bytes_per_row() + x / 8] & (0x80 >> (x % 8)) != 0
    }
    fn set(&mut self, x: usize, y: usize) {
        if x < self.width && y < self.height {
            let bpr = self.bytes_per_row();
            self.data[y * bpr + x / 8] |= 0x80 >> (x % 8);
        }
    }
    pub fn black_pixels(&self) -> usize {
        self.data.iter().map(|b| b.count_ones() as usize).sum()
    }

    /// ESC/POS raster image: `GS v 0`, sent in bands so small printer buffers cope.
    pub fn to_escpos(&self) -> Vec<u8> {
        const BAND: usize = 128;
        let bpr = self.bytes_per_row();
        let mut out = Vec::with_capacity(self.data.len() + 64);
        let mut y = 0;
        while y < self.height {
            let h = BAND.min(self.height - y);
            out.extend([0x1D, 0x76, 0x30, 0]);
            out.extend([(bpr & 0xFF) as u8, (bpr >> 8) as u8, (h & 0xFF) as u8, (h >> 8) as u8]);
            out.extend(&self.data[y * bpr..(y + h) * bpr]);
            y += h;
        }
        out
    }

    /// Portable bitmap (P4) bytes, for tests and visual checks.
    pub fn to_pbm(&self) -> Vec<u8> {
        let mut o = format!("P4\n{} {}\n", self.width, self.height).into_bytes();
        o.extend(&self.data);
        o
    }
}

/// A shaped piece of text: glyph ids with pen positions, and its total advance in pixels.
struct Shaped {
    glyphs: Vec<(GlyphId, f32, f32)>, // id, x offset, y offset
    advance: f32,
}

fn shape(face: &rustybuzz::Face, text: &str, rtl: bool, px: f32) -> Shaped {
    let scale = px / face.units_per_em() as f32;
    let mut buf = rustybuzz::UnicodeBuffer::new();
    buf.push_str(text);
    buf.set_direction(if rtl { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
    buf.guess_segment_properties();
    let out = rustybuzz::shape(face, &[], buf);
    let mut pen = 0.0f32;
    let mut glyphs = Vec::new();
    for (i, p) in out.glyph_infos().iter().zip(out.glyph_positions()) {
        glyphs.push((GlyphId(i.glyph_id as u16), pen + p.x_offset as f32 * scale, -(p.y_offset as f32) * scale));
        pen += p.x_advance as f32 * scale;
    }
    Shaped { glyphs, advance: pen }
}

fn is_rtl_char(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Shape a whole line in visual (left to right) order, resolving mixed Arabic/Latin/digit runs.
fn shape_line(face: &rustybuzz::Face, text: &str, base_rtl: bool, px: f32) -> Shaped {
    if text.is_empty() {
        return Shaped { glyphs: vec![], advance: 0.0 };
    }
    // Strings without any right-to-left letters (dates, amounts, "2 x 12.00") keep a
    // left-to-right base, otherwise their numbers and signs would be reordered.
    let base_rtl = base_rtl && text.chars().any(is_rtl_char);
    let level = if base_rtl { unicode_bidi::Level::rtl() } else { unicode_bidi::Level::ltr() };
    let info = BidiInfo::new(text, Some(level));
    let mut all = Shaped { glyphs: vec![], advance: 0.0 };
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            let s = shape(face, &text[run.clone()], rtl, px);
            for (g, x, y) in s.glyphs {
                all.glyphs.push((g, x + all.advance, y));
            }
            all.advance += s.advance;
        }
    }
    all
}

fn draw(bm: &mut Bitmap, font: &FontRef, s: &Shaped, x0: f32, baseline: f32, px: f32) {
    for (id, gx, gy) in &s.glyphs {
        let g = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(x0 + gx, baseline + gy));
        if let Some(o) = font.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|x, y, c| {
                if c > 0.45 {
                    let (px_, py_) = (b.min.x as i64 + x as i64, b.min.y as i64 + y as i64);
                    if px_ >= 0 && py_ >= 0 {
                        bm.set(px_ as usize, py_ as usize);
                    }
                }
            });
        }
    }
}

/// Splits `text` into lines no wider than `max` pixels, breaking at spaces (or anywhere if needed).
fn wrap(face: &rustybuzz::Face, text: &str, rtl: bool, max: f32) -> Vec<String> {
    let width = |s: &str| shape_line(face, s, rtl, FONT_PX).advance;
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if width(&cand) <= max || cur.is_empty() && cand.chars().count() <= 1 {
            cur = cand;
            continue;
        }
        if !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        // a single word wider than the paper: hard-break by characters
        let mut piece = String::new();
        for ch in word.chars() {
            let t = format!("{piece}{ch}");
            if width(&t) > max && !piece.is_empty() {
                lines.push(std::mem::take(&mut piece));
            }
            piece.push(ch);
        }
        cur = piece;
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Renders receipt rows to a bitmap `dots` wide. `rtl` mirrors the layout (Arabic).
pub fn render(rows: &[Row], rtl: bool, dots: usize) -> Result<Bitmap> {
    let face = rustybuzz::Face::from_slice(FONT, 0).ok_or_else(|| Error::Invalid("bundled font failed to load".into()))?;
    let font = FontRef::try_from_slice(FONT).map_err(|_| Error::Invalid("bundled font failed to load".into()))?;
    let ascent = font.as_scaled(PxScale::from(FONT_PX)).ascent();
    let w = dots as f32;
    let margin = 2.0f32;
    let usable = w - 2.0 * margin;

    // Layout pass: every item is (kind, text(s), y)
    enum Item {
        Rule,
        Line { s: String, align: i8 }, // -1 start-of-reading, 0 center
        Pair { label: String, value: String },
    }
    let mut items: Vec<Item> = Vec::new();
    for r in rows {
        match r {
            Row::Rule => items.push(Item::Rule),
            Row::Center(s) => {
                for l in wrap(&face, s, rtl, usable) {
                    items.push(Item::Line { s: l, align: 0 });
                }
            }
            Row::Text(s) => {
                for l in wrap(&face, s, rtl, usable) {
                    items.push(Item::Line { s: l, align: -1 });
                }
            }
            Row::Pair(l, v) => {
                let lw = shape_line(&face, l, rtl, FONT_PX).advance;
                let vw = shape_line(&face, v, rtl, FONT_PX).advance;
                if lw + vw + 8.0 > usable {
                    items.push(Item::Line { s: l.clone(), align: -1 });
                    items.push(Item::Pair { label: String::new(), value: v.clone() });
                } else {
                    items.push(Item::Pair { label: l.clone(), value: v.clone() });
                }
            }
        }
    }
    let height: usize = items.iter().map(|i| if matches!(i, Item::Rule) { RULE_H } else { LINE_H }).sum::<usize>() + 6;
    let mut bm = Bitmap::new(dots, height);
    let mut y = 0usize;
    for it in &items {
        match it {
            Item::Rule => {
                let ry = y + RULE_H / 2;
                for x in (margin as usize)..(dots - margin as usize) {
                    if x % 6 < 4 {
                        bm.set(x, ry);
                    }
                }
                y += RULE_H;
            }
            Item::Line { s, align } => {
                let sh = shape_line(&face, s, rtl, FONT_PX);
                let x = if *align == 0 {
                    ((w - sh.advance) / 2.0).max(margin)
                } else if rtl {
                    (w - margin - sh.advance).max(margin)
                } else {
                    margin
                };
                draw(&mut bm, &font, &sh, x, y as f32 + 4.0 + ascent, FONT_PX);
                y += LINE_H;
            }
            Item::Pair { label, value } => {
                let l = shape_line(&face, label, rtl, FONT_PX);
                let v = shape_line(&face, value, rtl, FONT_PX);
                // reading start is the right edge in RTL; the value goes to the opposite edge
                let (lx, vx) = if rtl { (w - margin - l.advance, margin) } else { (margin, w - margin - v.advance) };
                draw(&mut bm, &font, &l, lx, y as f32 + 4.0 + ascent, FONT_PX);
                draw(&mut bm, &font, &v, vx, y as f32 + 4.0 + ascent, FONT_PX);
                y += LINE_H;
            }
        }
    }
    Ok(bm)
}


/// Glyphs of `text` shaped for PDF output at `pt` points: (glyph id, x, y-down offset) in points,
/// plus the advance. Mixed Arabic/Latin text is already in visual order.
pub fn shape_for_pdf(text: &str, base_rtl: bool, pt: f32) -> Result<(Vec<(u16, f32, f32)>, f32)> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    const REF: f32 = 1000.0;
    type Shaped1000 = std::rc::Rc<(Vec<(u16, f32, f32)>, f32)>;
    thread_local! {
        // Parsing the font and shaping are the expensive parts. The font is parsed once per thread
        // and every string is shaped once at a reference size, then scaled (labels repeat a lot).
        static FACE: Option<rustybuzz::Face<'static>> = rustybuzz::Face::from_slice(FONT, 0);
        static CACHE: RefCell<HashMap<(String, bool), Shaped1000>> = RefCell::new(HashMap::new());
    }
    let key = (text.to_string(), base_rtl);
    let hit = CACHE.with(|c| c.borrow().get(&key).cloned());
    let shaped = match hit {
        Some(h) => h,
        None => {
            let h: Shaped1000 = FACE.with(|face| {
                let face = face.as_ref().ok_or_else(|| Error::Invalid("bundled font failed to load".into()))?;
                let s = shape_line(face, text, base_rtl, REF);
                Ok::<_, Error>(std::rc::Rc::new((s.glyphs.into_iter().map(|(g, x, y)| (g.0, x, y)).collect(), s.advance)))
            })?;
            CACHE.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() > 20_000 {
                    c.clear();
                }
                c.insert(key, h.clone());
            });
            h
        }
    };
    let k = pt / REF;
    Ok((shaped.0.iter().map(|(g, x, y)| (*g, x * k, y * k)).collect(), shaped.1 * k))
}

/// The bundled font file (embedded in generated PDFs).
pub fn font_bytes() -> &'static [u8] {
    FONT
}
