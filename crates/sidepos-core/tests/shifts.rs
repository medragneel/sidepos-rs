use sidepos_core::model::*;
use sidepos_core::Database;

fn setup() -> (Database, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let id = db
        .add_product(NewProduct {
            sku: "A".into(), barcode: None, name: "A".into(),
            price: 1000, cost: 400, stock: 10, low_stock_threshold: 1,
        })
        .unwrap();
    (db, id)
}

fn sale(db: &mut Database, key: &str, pid: i64, qty: i64, pay: Vec<PaymentInput>) -> SaleReceipt {
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: vec![CartLine { product_id: pid, qty, discount: 0 }],
        payments: pay,
    })
    .unwrap()
}

fn cash(a: i64) -> Vec<PaymentInput> { vec![PaymentInput { method: PaymentMethod::Cash, amount: a }] }
fn card(a: i64) -> Vec<PaymentInput> { vec![PaymentInput { method: PaymentMethod::Card, amount: a }] }

#[test]
fn only_one_open_shift() {
    let (mut db, _) = setup();
    assert!(db.current_shift().unwrap().is_none());
    db.open_shift(5000).unwrap();
    assert!(db.open_shift(1).is_err());
    assert_eq!(db.current_shift().unwrap().unwrap().opening_cash, 5000);
}

#[test]
fn close_shift_computes_expected_cash_net_of_change_card_and_refunds() {
    let (mut db, pid) = setup();
    db.open_shift(5000).unwrap();
    sale(&mut db, "k1", pid, 1, cash(2000));   // +1000 net (2000 in, 1000 change)
    sale(&mut db, "k2", pid, 2, card(2000));   // no cash
    let r = sale(&mut db, "k3", pid, 1, cash(1000)); // +1000
    db.refund_sale(r.sale_id, "customer returned").unwrap(); // -1000 cash
    let s = db.close_shift(6000).unwrap();
    assert_eq!(s.cash_sales, 2000);
    assert_eq!(s.cash_refunds, 1000);
    assert_eq!(s.expected_cash, 6000);
    assert_eq!(s.difference, 0);
    assert!(db.current_shift().unwrap().is_none());
    db.open_shift(0).unwrap(); // a new shift may start after closing
}

#[test]
fn shortage_is_reported_as_negative_difference() {
    let (mut db, pid) = setup();
    db.open_shift(0).unwrap();
    sale(&mut db, "k", pid, 1, cash(1000));
    assert_eq!(db.close_shift(900).unwrap().difference, -100);
}

#[test]
fn close_without_open_shift_fails() {
    let (mut db, _) = setup();
    assert!(db.close_shift(0).is_err());
}

#[test]
fn refund_restocks_once_and_keeps_ledger_consistent() {
    let (mut db, pid) = setup();
    let r = sale(&mut db, "k", pid, 3, cash(3000));
    assert_eq!(db.get_product(pid).unwrap().stock, 7);
    let rf = db.refund_sale(r.sale_id, "defective").unwrap();
    assert_eq!((rf.cash_amount, rf.card_amount), (3000, 0));
    assert_eq!(db.get_product(pid).unwrap().stock, 10);
    assert!(db.refund_sale(r.sale_id, "again").is_err(), "double refund must fail");
    assert_eq!(db.get_product(pid).unwrap().stock, 10);
    assert_eq!(db.movement_sum(pid).unwrap(), 10);
    assert_eq!(db.revenue_total().unwrap(), 0);
    db.verify_integrity().unwrap();
}

#[test]
fn split_payment_refund_goes_back_to_original_methods() {
    let (mut db, pid) = setup();
    let pay = vec![
        PaymentInput { method: PaymentMethod::Card, amount: 600 },
        PaymentInput { method: PaymentMethod::Cash, amount: 400 },
    ];
    let r = sale(&mut db, "k", pid, 1, pay);
    let rf = db.refund_sale(r.sale_id, "").unwrap();
    assert_eq!((rf.cash_amount, rf.card_amount), (400, 600));
}

#[test]
fn real_v1_database_with_data_upgrades_to_v2() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("old.db");
    {
        // Build a genuine v1 database by hand, with a sale already in it.
        let c = rusqlite::Connection::open(&p).unwrap();
        c.execute_batch(include_str!("../migrations/001_init.sql")).unwrap();
        c.execute_batch(
            "INSERT INTO products (sku,name,price,stock) VALUES ('A','A',100,5);
             INSERT INTO sales (receipt_no,idempotency_key,total,paid,change_given) VALUES ('R1','k',100,100,0);
             PRAGMA user_version = 1;",
        )
        .unwrap();
    }
    let mut db = Database::open(&p).unwrap();
    assert_eq!(db.schema_version().unwrap(), 12);
    assert_eq!(db.sales_count().unwrap(), 1, "existing data must survive the upgrade");
    db.open_shift(0).unwrap();
    db.verify_integrity().unwrap();
}
