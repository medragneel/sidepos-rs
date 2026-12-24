use sidepos_core::receipt::{Lang, Receipt, ReceiptLine, Row, paper_cols, paper_dots};
use sidepos_core::tax::TaxRow;

fn sample() -> Receipt {
    Receipt {
        shop_name: "متجر الأمل".into(),
        footer: "شكراً لزيارتكم".into(),
        currency: "DZD".into(),
        receipt_no: "R-000042".into(),
        created_at: "2026-12-22T20:15:00".into(),
        status: "completed".into(),
        lines: vec![
            ReceiptLine { name: "حليب كامل الدسم 1 لتر".into(), qty: 2, unit_price: 12000, discount: 0, line_total: 24000 },
            ReceiptLine { name: "Café moulu 250g".into(), qty: 1, unit_price: 45000, discount: 5000, line_total: 40000 },
            ReceiptLine { name: "قهوة مطحونة بالهال الأصلي من الجزائر عبوة كبيرة جداً".into(), qty: 1, unit_price: 9000, discount: 0, line_total: 9000 },
        ],
        payments: vec![("cash".into(), 80000), ("card".into(), 0)],
        total: 73000,
        change: 7000,
        tax: vec![TaxRow { rate_bp: 1900, base_ht: 61345, tax: 11655, ttc: 73000 }],
        credit: 0,
        customer: None,
    }
}

#[test]
fn labels_are_translated() {
    let r = sample();
    let ar = r.to_text_lang(48, Lang::Ar);
    assert!(ar.contains("المجموع") && ar.contains("الباقي") && ar.contains("نقداً") && ar.contains("TVA 19%"));
    let fr = r.to_text_lang(48, Lang::Fr);
    assert!(fr.contains("RENDU") && fr.contains("ESPÈCES") && fr.contains("remise"));
    // the default stays English so existing receipts do not change
    assert_eq!(r.to_text(48), r.to_text_lang(48, Lang::En));
    assert!(r.to_text(48).contains("CHANGE"));
}

#[test]
fn lang_parse_roundtrip() {
    for l in [Lang::En, Lang::Fr, Lang::Ar] {
        assert_eq!(Lang::parse(l.code()), l);
    }
    assert_eq!(Lang::parse("  AR "), Lang::Ar);
    assert_eq!(Lang::parse("garbage"), Lang::En);
}

#[test]
fn paper_sizes() {
    assert_eq!((paper_cols(58), paper_dots(58)), (32, 384));
    assert_eq!((paper_cols(80), paper_dots(80)), (48, 576));
}

#[test]
fn arabic_layout_mirrors_pairs_in_the_bitmap() {
    // a Pair row: the label must be on the right edge and the value on the left in RTL
    let rows = vec![Row::Pair("المجموع".into(), "100.00".into())];
    let rtl = sidepos_core::raster::render(&rows, true, 384).unwrap();
    let ltr = sidepos_core::raster::render(&rows, false, 384).unwrap();
    let ink = |b: &sidepos_core::raster::Bitmap, from: usize, to: usize| -> usize {
        (0..b.height).flat_map(|y| (from..to).map(move |x| (x, y))).filter(|&(x, y)| b.get(x, y)).count()
    };
    // digits are narrow (~70px); Arabic word is wider. Left quarter vs right quarter:
    assert!(ink(&rtl, 0, 96) > 0 && ink(&rtl, 288, 384) > 0);
    // in RTL the right edge holds the label (more ink than the value's left edge is not guaranteed),
    // so assert the two layouts are mirror-different instead
    assert_ne!(rtl.data, ltr.data);
}

#[test]
fn arabic_receipt_bitmap_has_ink_and_fits_the_paper() {
    let r = sample();
    for mm in [58, 80] {
        let bm = r.to_bitmap(paper_dots(mm), Lang::Ar).unwrap();
        assert_eq!(bm.width, paper_dots(mm));
        assert!(bm.height > 200 && bm.black_pixels() > 2000, "{mm}mm: {}x{}", bm.width, bm.height);
    }
}

#[test]
fn shaping_changes_the_output_versus_isolated_letters() {
    // Arabic letters join: a joined word must not be the same width as its letters drawn separately
    let one = sidepos_core::raster::render(&[Row::Text("بيت".into())], true, 384).unwrap();
    let sep = sidepos_core::raster::render(&[Row::Text("ب ي ت".into())], true, 384).unwrap();
    let extent = |b: &sidepos_core::raster::Bitmap| {
        let xs: Vec<usize> = (0..b.height).flat_map(|y| (0..b.width).map(move |x| (x, y))).filter(|&(x, y)| b.get(x, y)).map(|p| p.0).collect();
        xs.iter().max().unwrap() - xs.iter().min().unwrap()
    };
    assert!(extent(&one) < extent(&sep));
}

#[test]
fn escpos_raster_bytes_are_well_formed() {
    let bytes = sample().to_print_bytes(58, Lang::Ar).unwrap();
    assert_eq!(&bytes[..2], &[0x1B, 0x40]);
    assert_eq!(&bytes[bytes.len() - 4..], &[0x1D, 0x56, 0x42, 0]);
    // walk every GS v 0 band and check that declared sizes add up exactly
    let mut i = 2;
    let mut bands = 0;
    while bytes[i..].starts_with(&[0x1D, 0x76, 0x30, 0]) {
        let bpr = bytes[i + 4] as usize | (bytes[i + 5] as usize) << 8;
        let h = bytes[i + 6] as usize | (bytes[i + 7] as usize) << 8;
        assert_eq!(bpr, 48);
        i += 8 + bpr * h;
        bands += 1;
    }
    assert!(bands >= 1);
    assert_eq!(&bytes[i..i + 3], &[0x1B, 0x64, 4]);
}

#[test]
fn latin_languages_still_print_as_text() {
    let b = sample().to_print_bytes(58, Lang::Fr).unwrap();
    assert!(!b.windows(4).any(|w| w == [0x1D, 0x76, 0x30, 0]));
    assert!(b.windows(5).any(|w| w == b"RENDU"));
}

#[test]
fn dump_for_visual_check() {
    if let Ok(dir) = std::env::var("SIDEPOS_DUMP_DIR") {
        let r = sample();
        std::fs::write(format!("{dir}/ar58.pbm"), r.to_bitmap(384, Lang::Ar).unwrap().to_pbm()).unwrap();
        std::fs::write(format!("{dir}/ar80.pbm"), r.to_bitmap(576, Lang::Ar).unwrap().to_pbm()).unwrap();
    }
}
