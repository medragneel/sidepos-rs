use sidepos_core::model::*;
use sidepos_core::{Database, Error};

fn product(sku: &str, price: i64, stock: i64) -> NewProduct {
    NewProduct {
        sku: sku.into(),
        barcode: Some(format!("BC-{sku}")),
        name: format!("Item {sku}"),
        price,
        cost: price / 2,
        stock,
        low_stock_threshold: 2,
    }
}

fn cash(amount: i64) -> Vec<PaymentInput> {
    vec![PaymentInput { method: PaymentMethod::Cash, amount }]
}

fn req(key: &str, lines: Vec<(i64, i64)>, payments: Vec<PaymentInput>) -> CheckoutRequest {
    CheckoutRequest {
        idempotency_key: key.into(),
        lines: lines.into_iter().map(|(product_id, qty)| CartLine { product_id, qty, discount: 0 }).collect(),
        payments,
    }
}

#[test]
fn checkout_deducts_stock_and_records_everything() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 1000, 10)).unwrap();
    let b = db.add_product(product("B", 250, 5)).unwrap();
    let r = db.checkout(req("k1", vec![(a, 2), (b, 3)], cash(3000))).unwrap();
    assert_eq!(r.total, 2750);
    assert_eq!(r.change, 250);
    assert_eq!(db.get_product(a).unwrap().stock, 8);
    assert_eq!(db.get_product(b).unwrap().stock, 2);
    assert_eq!(db.revenue_total().unwrap(), 2750);
    db.verify_integrity().unwrap();
}

#[test]
fn insufficient_stock_rolls_back_everything() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 1000, 10)).unwrap();
    let b = db.add_product(product("B", 250, 1)).unwrap();
    // Line A is valid, line B is not: A must not be deducted.
    let err = db.checkout(req("k1", vec![(a, 2), (b, 5)], cash(99999))).unwrap_err();
    assert!(matches!(err, Error::InsufficientStock { .. }));
    assert_eq!(db.get_product(a).unwrap().stock, 10);
    assert_eq!(db.sales_count().unwrap(), 0);
}

#[test]
fn same_product_on_two_lines_cannot_oversell() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 100, 3)).unwrap();
    let err = db.checkout(req("k1", vec![(a, 2), (a, 2)], cash(1000))).unwrap_err();
    assert!(matches!(err, Error::InsufficientStock { .. }));
    assert_eq!(db.get_product(a).unwrap().stock, 3);
}

#[test]
fn retry_with_same_key_does_not_duplicate_sale() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 1000, 10)).unwrap();
    let first = db.checkout(req("same", vec![(a, 1)], cash(1000))).unwrap();
    let second = db.checkout(req("same", vec![(a, 1)], cash(1000))).unwrap();
    assert!(!first.already_existed);
    assert!(second.already_existed);
    assert_eq!(first.sale_id, second.sale_id);
    assert_eq!(db.get_product(a).unwrap().stock, 9);
    assert_eq!(db.sales_count().unwrap(), 1);
}

#[test]
fn underpayment_is_rejected_without_side_effects() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 1000, 10)).unwrap();
    let err = db.checkout(req("k", vec![(a, 1)], cash(500))).unwrap_err();
    assert!(matches!(err, Error::Underpaid { .. }));
    assert_eq!(db.get_product(a).unwrap().stock, 10);
}

#[test]
fn split_payment_and_card_overpay_rules() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 1000, 10)).unwrap();
    let split = vec![
        PaymentInput { method: PaymentMethod::Card, amount: 600 },
        PaymentInput { method: PaymentMethod::Cash, amount: 400 },
    ];
    assert_eq!(db.checkout(req("ok", vec![(a, 1)], split)).unwrap().change, 0);
    let card_over = vec![PaymentInput { method: PaymentMethod::Card, amount: 1500 }];
    assert!(db.checkout(req("bad", vec![(a, 1)], card_over)).is_err());
}

#[test]
fn discount_applies_and_cannot_exceed_line() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 1000, 10)).unwrap();
    let mut r = req("d1", vec![(a, 2)], cash(5000));
    r.lines[0].discount = 300;
    assert_eq!(db.checkout(r).unwrap().total, 1700);
    let mut bad = req("d2", vec![(a, 1)], cash(5000));
    bad.lines[0].discount = 1001;
    assert!(db.checkout(bad).is_err());
}

#[test]
fn stock_ledger_always_explains_stock() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 100, 10)).unwrap();
    db.checkout(req("k1", vec![(a, 3)], cash(300))).unwrap();
    db.adjust_stock(a, -1).unwrap();
    db.adjust_stock(a, 5).unwrap();
    let stock = db.get_product(a).unwrap().stock;
    assert_eq!(stock, 11);
    assert_eq!(db.movement_sum(a).unwrap(), stock);
}

#[test]
fn barcode_lookup_search_and_low_stock() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(product("A", 100, 10)).unwrap();
    db.add_product(product("B", 100, 1)).unwrap();
    assert_eq!(db.find_by_barcode("BC-A").unwrap().unwrap().id, a);
    assert!(db.find_by_barcode("nope").unwrap().is_none());
    assert_eq!(db.search_products("item a").unwrap().len(), 1);
    assert_eq!(db.low_stock().unwrap().len(), 1);
}

#[test]
fn data_survives_reopen_and_backup_restores() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pos.db");
    let a;
    {
        let mut db = Database::open(&path).unwrap();
        a = db.add_product(product("A", 100, 10)).unwrap();
        db.checkout(req("k", vec![(a, 4)], cash(400))).unwrap();
        // dropped without any explicit "save": simulates app killed after commit
    }
    let db = Database::open(&path).unwrap();
    assert_eq!(db.get_product(a).unwrap().stock, 6);
    db.verify_integrity().unwrap();

    let backup = dir.path().join("backup.db");
    db.backup_to(&backup).unwrap();
    let restored = Database::open(&backup).unwrap();
    assert_eq!(restored.get_product(a).unwrap().stock, 6);
    assert_eq!(restored.sales_count().unwrap(), 1);
    restored.verify_integrity().unwrap();
}

#[test]
fn migrations_are_idempotent_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pos.db");
    let v1 = Database::open(&path).unwrap().schema_version().unwrap();
    let v2 = Database::open(&path).unwrap().schema_version().unwrap();
    assert_eq!(v1, 11);
    assert_eq!(v1, v2);
}

#[test]
fn backup_auto_creates_verified_timestamped_copy() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Database::open(dir.path().join("pos.db")).unwrap();
    let a = db.add_product(product("A", 100, 5)).unwrap();
    let path = db.backup_auto(dir.path().join("backups")).unwrap();
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("sidepos-") && name.ends_with(".db") && name.len() == "sidepos-20260101-120000.db".len());
    assert_eq!(Database::open(&path).unwrap().get_product(a).unwrap().stock, 5);
}
