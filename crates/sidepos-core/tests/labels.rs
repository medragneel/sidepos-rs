use sidepos_core::labels::*;
use sidepos_core::Error;

fn item(name: &str, code: &str, copies: u32) -> LabelItem {
    LabelItem { name: name.into(), price: 12550, code: code.into(), sku: "PRD-016".into(), category: Some("Épicerie".into()), brand: String::new(), weight: String::new(), copies }
}

#[test]
fn checksum_matches_the_published_example() {
    // "PJJ123C" in Code 128 B has checksum 55 (104 + weighted sum, mod 103).
    let v = code128_values("PJJ123C").unwrap();
    assert_eq!(v[0], 104);
    assert_eq!(*v.last().unwrap(), 55);
}

#[test]
fn digits_use_the_compact_set_and_odd_or_short_text_uses_b() {
    assert_eq!(code128_values("6130012345678").unwrap()[0], 104, "odd length falls back to B");
    assert_eq!(code128_values("613001234567").unwrap()[0], 105);
    assert_eq!(code128_values("12").unwrap()[0], 104, "very short stays in B");
}

#[test]
fn bars_are_well_formed() {
    for text in ["A1", "6130012345678", "613001234567", "Lait 1L"] {
        let runs = code128_runs(text).unwrap();
        // every symbol is 11 modules wide (the stop is 13); a bar run starts and ends the code
        let symbols = code128_values(text).unwrap().len() + 1;
        assert_eq!(runs.iter().sum::<u32>() as usize, 11 * (symbols - 1) + 13, "{text}");
        assert_eq!(runs.len() % 2, 1, "starts and ends with a bar: {text}");
    }
}

#[test]
fn bad_barcode_text_is_refused() {
    assert!(code128_values("").is_err());
    assert!(code128_values("café").is_err());
    assert!(code128_values("أحمد").is_err());
}

fn style() -> LabelStyle {
    LabelStyle { shop: "Tcom DZ".into(), tagline: "Qualité au meilleur prix".into(), currency: "DA".into(), lang: sidepos_core::receipt::Lang::Fr }
}

fn page_count(pdf: &[u8]) -> usize {
    String::from_utf8_lossy(pdf).matches("/Type /Page ").count()
}

#[test]
fn pdf_is_valid_and_paginates_a_sheet() {
    let items = [item("Lait", "6130012345678", 30), item("حليب", "A1", 10)];
    let pdf = labels_pdf(&items, layout_by_key("a4_3x8"), &style()).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.4") && pdf.ends_with(b"%%EOF\n"));
    // 40 labels, 3 columns x 7 rows (297 - 16 mm margins / 37 mm) = 21 per page -> 2 pages
    assert_eq!(page_count(&pdf), 2);
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/MediaBox [0 0 595.276 841.89]"), "A4");
}

#[test]
fn roll_prints_one_page_per_label_at_the_label_size() {
    let pdf = labels_pdf(&[item("Lait", "123456", 3)], layout_by_key("roll_50x30"), &style()).unwrap();
    assert_eq!(page_count(&pdf), 3);
    assert!(String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 141.732 85.039]"));
}

#[test]
fn xref_offsets_point_at_their_objects() {
    let pdf = labels_pdf(&[item("Lait", "123456", 1)], layout_by_key("roll_40x25"), &style()).unwrap();
    let find = |needle: &[u8], from: usize| pdf[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from);
    let mut sx = 0;
    while let Some(p) = find(b"startxref\n", sx) { sx = p + 1; }
    let sx = sx - 1;
    let start: usize = std::str::from_utf8(&pdf[sx + 10..]).unwrap().lines().next().unwrap().parse().unwrap();
    assert!(pdf[start..].starts_with(b"xref"));
    let table = String::from_utf8_lossy(&pdf[start..]).to_string();
    let entries: Vec<&str> = table.lines().skip(3).take_while(|l| l.ends_with(" n ")).collect();
    assert!(entries.len() >= 8);
    for (i, e) in entries.iter().enumerate() {
        let off: usize = e[..10].parse().unwrap();
        assert!(pdf[off..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
    }
}

#[test]
fn every_style_and_language_renders() {
    for lang in [sidepos_core::receipt::Lang::En, sidepos_core::receipt::Lang::Fr, sidepos_core::receipt::Lang::Ar] {
        for l in LAYOUTS {
            let mut st = style();
            st.lang = lang;
            let it = item("Un nom de produit vraiment très très long qui ne tient pas", "SKU-1", 1);
            assert!(labels_pdf(&[it], *l, &st).is_ok());
            st.shop.clear();
            st.tagline.clear();
            assert!(labels_pdf(&[item("أحمد", "٣", 1)], *l, &st).is_ok(), "barcode that cannot be encoded still prints");
        }
    }
}

#[test]
fn limits_and_empty_lists_are_refused() {
    let l = layout_by_key("a4_3x8");
    assert!(matches!(labels_pdf(&[], l, &style()), Err(Error::Invalid(_))));
    assert!(labels_pdf(&[item("A", "1", 0)], l, &style()).is_err());
    assert!(labels_pdf(&[item("A", "1", 501)], l, &style()).is_err());
    let many: Vec<_> = (0..5).map(|_| item("A", "1", 500)).collect();
    assert!(labels_pdf(&many, l, &style()).is_err());
    assert!(labels_escpos(&[], 58, "").is_err());
}

#[test]
fn thermal_bytes_have_name_price_native_barcode_and_one_cut_per_label() {
    let b = labels_escpos(&[item("Lait", "613001234567", 2)], 58, "DA").unwrap();
    let has = |needle: &[u8]| b.windows(needle.len()).filter(|w| *w == needle).count();
    assert_eq!(has(&[0x1D, 0x56, 0x42, 0]), 2, "a cut after each label");
    assert_eq!(has(&[0x1D, 0x6B, 73]), 2, "Code 128 command");
    assert_eq!(has(b"{C"), 2, "digits use set C");
    assert_eq!(has(b"Lait"), 2);
    assert_eq!(has(b"125.50 DA"), 2);
}

#[test]
fn arabic_names_are_sent_as_an_image() {
    let b = labels_escpos(&[item("حليب", "A1", 1)], 58, "DA").unwrap();
    assert!(b.windows(4).any(|w| w == [0x1D, 0x76, 0x30, 0x00]), "raster image command present");
}

#[test]
fn unknown_layout_key_falls_back_to_the_first() {
    assert_eq!(layout_by_key("nope").key, "a4_3x8");
    assert!(LAYOUTS.iter().any(|l| l.roll) && LAYOUTS.iter().any(|l| !l.roll));
}

/// The module pattern must equal what an independent Code 128 implementation (python-barcode)
/// produces; these strings were generated with it.
#[test]
fn modules_equal_an_independent_implementation() {
    fn bits(text: &str) -> String {
        let mut out = String::new();
        for (i, w) in code128_runs(text).unwrap().iter().enumerate() {
            out.push_str(&(if i % 2 == 0 { "1" } else { "0" }).repeat(*w as usize));
        }
        out
    }
    assert_eq!(bits("PJJ123C"), PJJ);
    assert_eq!(bits("613001234567"), DIGITS);
}

const PJJ: &str = "1101001000011101110110101101110001011011100010011100110110011100101100101110010001000110111010001101100011101011";
const DIGITS: &str = "11010011100110010000101101101100011001101100111011011101011101100010000101100110111001001100011101011";

#[test]
fn header_follows_the_receipt_settings() {
    use sidepos_core::db::Database;
    let mut db = Database::open_in_memory().unwrap();
    db.set_setting("shop_name", "  Épicerie Nour ").unwrap();
    db.set_setting("receipt_footer", "Merci de votre visite\nÉchange sous 3 jours").unwrap();
    assert_eq!(db.label_header(), ("Épicerie Nour".to_string(), "Merci de votre visite".to_string()));
    db.set_label_tagline("Le goût du bled").unwrap();
    assert_eq!(db.label_header().1, "Le goût du bled");
    db.set_setting("shop_name", "Nouveau nom").unwrap();
    assert_eq!(db.label_header().0, "Nouveau nom", "changes are picked up immediately");
    assert!(db.set_label_tagline(&"x".repeat(81)).is_err());
}

#[test]
fn a_big_batch_is_generated_quickly() {
    let items: Vec<_> = (0..40).map(|i| item(&format!("Produit numéro {i} avec un nom assez long"), "6130012345678", 50)).collect();
    let t = std::time::Instant::now();
    let pdf = labels_pdf(&items, layout_by_key("a4_3x8"), &style()).unwrap();
    assert!(pdf.len() > 100_000);
    assert!(t.elapsed().as_secs() < 20, "2000 labels took {:?}", t.elapsed());
    eprintln!("2000 labels in {:?} (debug build)", t.elapsed());
}
