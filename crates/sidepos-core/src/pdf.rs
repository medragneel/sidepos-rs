//! A tiny PDF writer: pages of vector shapes and text in one embedded TrueType font (DejaVu Sans,
//! shaped by rustybuzz so Arabic joins correctly). No dependencies and no internet needed.
//! Coordinates are millimetres from the top-left corner of the page.

use crate::raster;
use crate::Result;

const PT_PER_MM: f32 = 72.0 / 25.4;

pub struct Page {
    pub w_mm: f32,
    pub h_mm: f32,
    ops: String,
}

fn n(v: f32) -> String {
    let s = format!("{:.3}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl Page {
    pub fn new(w_mm: f32, h_mm: f32) -> Page {
        Page { w_mm, h_mm, ops: String::new() }
    }
    fn x(&self, mm: f32) -> String { n(mm * PT_PER_MM) }
    fn y(&self, mm: f32) -> String { n((self.h_mm - mm) * PT_PER_MM) }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, gray: f32) {
        self.ops.push_str(&format!("{} g {} {} {} {} re f\n", n(gray), self.x(x), self.y(y + h), self.x(w), n(h * PT_PER_MM)));
    }

    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width_mm: f32) {
        self.ops.push_str(&format!("0 G {} w {} {} m {} {} l S\n", n(width_mm * PT_PER_MM), self.x(x1), self.y(y1), self.x(x2), self.y(y2)));
    }

    fn rounded_path(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let k = 0.5523 * r;
        let (l, t, rt, b) = (x, y, x + w, y + h);
        let p = |a: f32, c: f32| format!("{} {}", self.x(a), self.y(c));
        let s = format!(
            "{} m {} l {} {} {} c {} l {} {} {} c {} l {} {} {} c {} l {} {} {} c h\n",
            p(l + r, t), p(rt - r, t), p(rt - r + k, t), p(rt, t + r - k), p(rt, t + r),
            p(rt, b - r), p(rt, b - r + k), p(rt - r + k, b), p(rt - r, b),
            p(l + r, b), p(l + r - k, b), p(l, b - r + k), p(l, b - r),
            p(l, t + r), p(l, t + r - k), p(l + r - k, t), p(l + r, t),
        );
        self.ops.push_str(&s);
    }

    pub fn rounded_fill(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, gray: f32) {
        self.ops.push_str(&format!("{} g\n", n(gray)));
        self.rounded_path(x, y, w, h, r);
        self.ops.push_str("f\n");
    }

    pub fn rounded_stroke(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width_mm: f32) {
        self.ops.push_str(&format!("0 G {} w\n", n(width_mm * PT_PER_MM)));
        self.rounded_path(x, y, w, h, r);
        self.ops.push_str("S\n");
    }

    /// Width in mm of `text` set at `em_mm` (the font size in millimetres).
    pub fn text_width(text: &str, em_mm: f32, rtl: bool) -> f32 {
        raster::shape_for_pdf(text, rtl, 1000.0).map(|(_, a)| a / 1000.0 * em_mm).unwrap_or(0.0)
    }

    /// Draws `text` with its left edge at `x` and baseline at `y`. `bold` thickens the strokes.
    pub fn text(&mut self, text: &str, x: f32, y: f32, em_mm: f32, bold: bool, white: bool, rtl: bool) {
        let pt = em_mm * PT_PER_MM;
        let Ok((glyphs, _)) = raster::shape_for_pdf(text, rtl, pt) else { return };
        let g = if white { "1" } else { "0" };
        self.ops.push_str(&format!("{g} g {g} G\n"));
        if bold {
            self.ops.push_str(&format!("2 Tr {} w\n", n(pt * 0.055)));
        }
        for (gid, gx, gy) in glyphs {
            self.ops.push_str(&format!(
                "BT /F1 {} Tf 1 0 0 1 {} {} Tm <{:04X}> Tj ET\n",
                n(pt),
                n(x * PT_PER_MM + gx),
                n((self.h_mm - y) * PT_PER_MM - gy),
                gid
            ));
        }
        if bold {
            self.ops.push_str("0 Tr\n");
        }
    }
}

/// Serialises pages into a PDF file.
pub fn write(pages: &[Page]) -> Result<Vec<u8>> {
    let font = raster::font_bytes();
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let obj = |out: &mut Vec<u8>, offsets: &mut Vec<usize>, body: Vec<u8>| {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", offsets.len()).bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
    };
    let page_obj = |i: usize| 7 + 2 * i;
    // 1 catalog, 2 pages, 3 type0 font, 4 cid font, 5 descriptor, 6 font file, then page/content pairs
    obj(&mut out, &mut offsets, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", page_obj(i))).collect();
    obj(&mut out, &mut offsets, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).into_bytes());
    obj(&mut out, &mut offsets, b"<< /Type /Font /Subtype /Type0 /BaseFont /DejaVuSans /Encoding /Identity-H /DescendantFonts [4 0 R] >>".to_vec());
    obj(&mut out, &mut offsets, b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /DejaVuSans /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 5 0 R /CIDToGIDMap /Identity /DW 600 >>".to_vec());
    obj(&mut out, &mut offsets, b"<< /Type /FontDescriptor /FontName /DejaVuSans /Flags 4 /FontBBox [-1021 -463 1793 1232] /ItalicAngle 0 /Ascent 928 /Descent -236 /CapHeight 729 /StemV 80 /FontFile2 6 0 R >>".to_vec());
    let mut ff = format!("<< /Length {} /Length1 {} >>\nstream\n", font.len(), font.len()).into_bytes();
    ff.extend(font);
    ff.extend(b"\nendstream");
    obj(&mut out, &mut offsets, ff);
    for (i, p) in pages.iter().enumerate() {
        let content = p.ops.as_bytes();
        obj(
            &mut out,
            &mut offsets,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
                n(p.w_mm * PT_PER_MM),
                n(p.h_mm * PT_PER_MM),
                page_obj(i) + 1
            )
            .into_bytes(),
        );
        let mut c = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        c.extend(content);
        c.extend(b"\nendstream");
        obj(&mut out, &mut offsets, c);
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).bytes());
    for o in &offsets {
        out.extend(format!("{:010} 00000 n \n", o).bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n", offsets.len() + 1, xref).bytes());
    Ok(out)
}
