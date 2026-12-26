use sidepos_core::csvio::CsvFormat;
use sidepos_core::model::*;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn prod(db: &mut Database, sku: &str, stock: i64, cost: i64) -> i64 {
    db.add_product(NewProduct { sku: sku.into(), barcode: None, name: format!("P-{sku}"), price: cost * 2, cost, stock, low_stock_threshold: 0 }).unwrap()
}
fn setup() -> (Database, i64, i64, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let (a, b, c) = (prod(&mut db, "A", 10, 100), prod(&mut db, "B", 5, 200), prod(&mut db, "C", 0, 50));
    (db, a, b, c)
}
fn stock(db: &Database, id: i64) -> i64 { db.get_product(id).unwrap().stock }
fn sale(db: &mut Database, key: &str, pid: i64, qty: i64) {
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: vec![CartLine { product_id: pid, qty, discount: 0 }],
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 1_000_000 }],
    })
    .unwrap();
}

#[test]
fn a_count_snapshots_active_products_only_and_only_one_may_be_open() {
    let (mut db, a, b, _c) = setup();
    db.remove_product(b).ok();
    let id = db.start_count("june").unwrap();
    let c = db.get_count(id).unwrap();
    assert_eq!((c.number.as_str(), c.status.as_str(), c.note.as_str()), ("SC-0001", "draft", "june"));
    assert!(c.lines.iter().all(|l| l.counted.is_none()));
    assert!(c.lines.iter().any(|l| l.product_id == a && l.expected == 10));
    assert!(matches!(db.start_count(""), Err(Error::Invalid(_))));
    db.cancel_count(id).unwrap();
    assert!(db.start_count("again").is_ok());
}

#[test]
fn applying_turns_differences_into_adjustments_and_values_them() {
    let (mut db, a, b, c) = setup();
    let id = db.start_count("").unwrap();
    db.set_counted(id, a, Some(8)).unwrap(); // 2 missing
    db.set_counted(id, b, Some(9)).unwrap(); // 4 extra
    db.set_counted(id, c, Some(0)).unwrap(); // same
    let r = db.apply_count(id).unwrap();
    assert_eq!((r.counted_lines, r.adjusted_lines, r.units_over, r.units_short), (3, 2, 4, 2));
    assert_eq!((r.value_over, r.value_short), (800, 200));
    assert_eq!((stock(&db, a), stock(&db, b), stock(&db, c)), (8, 9, 0));
    // the movement ledger still explains stock
    assert_eq!(db.movement_sum(a).unwrap(), 8);
    assert_eq!(db.movement_sum(b).unwrap(), 9);
    let c = db.get_count(id).unwrap();
    assert_eq!(c.status, "applied");
    assert!(c.applied_at.is_some());
    // applied: frozen
    assert!(matches!(db.set_counted(id, a, Some(1)), Err(Error::Invalid(_))));
    assert!(matches!(db.apply_count(id), Err(Error::Invalid(_))));
    assert!(matches!(db.cancel_count(id), Err(Error::Invalid(_))));
    // and a new count can start
    assert!(db.start_count("").is_ok());
}

#[test]
fn uncounted_products_are_left_alone_and_nothing_counted_is_refused() {
    let (mut db, a, b, _c) = setup();
    let id = db.start_count("").unwrap();
    assert!(matches!(db.apply_count(id), Err(Error::Invalid(_))));
    db.set_counted(id, a, Some(7)).unwrap();
    db.apply_count(id).unwrap();
    assert_eq!((stock(&db, a), stock(&db, b)), (7, 5));
}

#[test]
fn sales_during_the_count_are_not_lost() {
    let (mut db, a, _b, _c) = setup();
    let id = db.start_count("").unwrap();
    sale(&mut db, "k1", a, 3); // stock 10 -> 7 while shelves are being counted
    db.set_counted(id, a, Some(9)).unwrap(); // counted 9 against an expected 10: one missing
    db.apply_count(id).unwrap();
    assert_eq!(stock(&db, a), 6, "7 now, minus the 1 that was found missing");
    assert_eq!(db.movement_sum(a).unwrap(), 6);
}

#[test]
fn a_count_that_would_make_stock_negative_changes_nothing() {
    let (mut db, a, b, _c) = setup();
    let id = db.start_count("").unwrap();
    sale(&mut db, "k", b, 5); // b is now 0
    db.set_counted(id, a, Some(12)).unwrap(); // would be fine
    db.set_counted(id, b, Some(0)).unwrap(); // expected 5, counted 0: -5 on a stock of 0
    assert!(matches!(db.apply_count(id), Err(Error::Invalid(_))));
    assert_eq!((stock(&db, a), stock(&db, b)), (10, 0), "all or nothing");
    assert_eq!(db.get_count(id).unwrap().status, "draft");
}

#[test]
fn input_validation_and_count_the_rest_as_expected() {
    let (mut db, a, b, c) = setup();
    let id = db.start_count("").unwrap();
    assert!(matches!(db.set_counted(id, a, Some(-1)), Err(Error::Invalid(_))));
    assert!(matches!(db.set_counted(id, a, Some(2_000_000)), Err(Error::Invalid(_))));
    assert!(matches!(db.set_counted(id, 9999, Some(1)), Err(Error::NotFound(_))));
    assert!(matches!(db.set_counted(9999, a, Some(1)), Err(Error::NotFound(_))));
    db.set_counted(id, a, Some(4)).unwrap();
    db.set_counted(id, a, None).unwrap();
    db.set_counted(id, a, Some(4)).unwrap();
    assert_eq!(db.count_rest_as_expected(id).unwrap(), 2);
    let r = db.apply_count(id).unwrap();
    assert_eq!((r.counted_lines, r.adjusted_lines), (3, 1));
    assert_eq!((stock(&db, a), stock(&db, b), stock(&db, c)), (4, 5, 0));
}

#[test]
fn applied_counts_are_frozen_even_against_raw_sql() {
    let (mut db, a, _b, _c) = setup();
    let id = db.start_count("").unwrap();
    db.set_counted(id, a, Some(1)).unwrap();
    db.apply_count(id).unwrap();
    let path = std::env::temp_dir().join(format!("sc-frozen-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    db.backup_to(&path).unwrap();
    let c = rusqlite::Connection::open(&path).unwrap();
    assert!(c.execute("UPDATE stock_counts SET note='x' WHERE id=?1", [id]).is_err());
    assert!(c.execute("DELETE FROM stock_counts WHERE id=?1", [id]).is_err());
    assert!(c.execute("UPDATE stock_count_lines SET counted=99 WHERE count_id=?1", [id]).is_err());
    assert!(c.execute("DELETE FROM stock_count_lines WHERE count_id=?1", [id]).is_err());
    drop(c);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn csv_lists_the_differences_with_a_total() {
    let (mut db, a, b, _c) = setup();
    let id = db.start_count("").unwrap();
    db.set_counted(id, a, Some(8)).unwrap();
    db.set_counted(id, b, Some(5)).unwrap();
    let csv = String::from_utf8(db.export_count_csv(id, true, CsvFormat::STANDARD).unwrap()).unwrap();
    assert!(csv.contains("P-A") && !csv.contains("P-B"), "{csv}");
    assert!(csv.contains("TOTAL"));
    let all = String::from_utf8(db.export_count_csv(id, false, CsvFormat::STANDARD).unwrap()).unwrap();
    assert!(all.contains("P-B"));
}

#[test]
fn only_owner_and_manager_may_count() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("boss", "1234", Role::Owner).unwrap();
    db.login("boss", "1234").unwrap();
    let a = prod(&mut db, "A", 3, 10);
    db.create_user("mgr", "2222", Role::Manager).unwrap();
    db.create_user("cash", "3333", Role::Cashier).unwrap();
    db.login("cash", "3333").unwrap();
    assert!(matches!(db.start_count(""), Err(Error::Forbidden(_))));
    assert!(matches!(db.list_counts(5), Err(Error::Forbidden(_))));
    db.login("mgr", "2222").unwrap();
    let id = db.start_count("").unwrap();
    db.set_counted(id, a, Some(2)).unwrap();
    db.apply_count(id).unwrap();
    assert_eq!(db.list_counts(5).unwrap()[0].status, "applied");
}
