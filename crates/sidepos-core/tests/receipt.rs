use sidepos_core::model::*;
use sidepos_core::receipt::write_raw;
use sidepos_core::Database;

fn sold() -> (Database, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(NewProduct {
        sku: "A".into(), barcode: None, name: "Café crème".into(),
        price: 12050, cost: 5000, stock: 10, low_stock_threshold: 1,
    }).unwrap();
    db.set_setting("shop_name", "Boutique Alger").unwrap();
    let r = db.checkout(CheckoutRequest {
        idempotency_key: "k".into(),
        lines: vec![CartLine { product_id: a, qty: 2, discount: 500 }],
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 30000 }],
    }).unwrap();
    (db, r.sale_id)
}

#[test]
fn receipt_data_matches_sale() {
    let (db, id) = sold();
    let r = db.get_receipt(id).unwrap();
    assert_eq!(r.shop_name, "Boutique Alger");
    assert_eq!(r.total, 23600);
    assert_eq!(r.change, 6400);
    assert_eq!(r.lines.len(), 1);
    assert_eq!(r.payments, vec![("cash".to_string(), 30000)]);
}

#[test]
fn text_fits_width_and_shows_amounts() {
    let (db, id) = sold();
    let r = db.get_receipt(id).unwrap();
    for width in [32, 48] {
        let t = r.to_text(width);
        assert!(t.lines().all(|l| l.chars().count() <= width), "line too wide at {width}:\n{t}");
        assert!(t.contains("TOTAL") && t.contains("236.00") && t.contains("CHANGE") && t.contains("64.00"));
        assert!(t.contains("discount") && t.contains("-5.00"));
    }
}

#[test]
fn escpos_has_init_codepage_cut_and_accents() {
    let (db, id) = sold();
    let b = db.get_receipt(id).unwrap().to_escpos(32);
    assert_eq!(&b[..5], &[0x1B, 0x40, 0x1B, 0x74, 19]);
    assert_eq!(&b[b.len() - 4..], &[0x1D, 0x56, 0x42, 0]);
    assert!(b.contains(&0x82), "é must be encoded as CP858 0x82");
    assert!(b.iter().all(|&x| x != 0xC3), "no UTF-8 lead bytes may reach the printer");
}

#[test]
fn refunded_sale_receipt_is_marked() {
    let (mut db, id) = sold();
    db.refund_sale(id, "").unwrap();
    assert!(db.get_receipt(id).unwrap().to_text(32).contains("*** REFUNDED ***"));
}

#[test]
fn write_raw_writes_exact_bytes() {
    let (db, id) = sold();
    let bytes = db.get_receipt(id).unwrap().to_escpos(48);
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("printer.bin");
    write_raw(&p, &bytes).unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), bytes);
}

#[test]
fn settings_roundtrip() {
    let mut db = Database::open_in_memory().unwrap();
    assert_eq!(db.get_setting("receipt_footer").unwrap(), "Thank you!");
    db.set_setting("receipt_footer", "Merci").unwrap();
    assert_eq!(db.get_setting("receipt_footer").unwrap(), "Merci");
}
