use sidepos_core::model::*;
use sidepos_core::refunds::RefundLine;
use sidepos_core::reports::Grain;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn setup() -> (Database, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let id = db
        .add_product(NewProduct {
            sku: "A".into(), barcode: None, name: "A".into(),
            price: 1000, cost: 400, stock: 20, low_stock_threshold: 1,
        })
        .unwrap();
    (db, id)
}

fn pay(method: PaymentMethod, amount: i64) -> PaymentInput { PaymentInput { method, amount } }

fn sale(db: &mut Database, key: &str, pid: i64, qty: i64, discount: i64, p: Vec<PaymentInput>) -> SaleReceipt {
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: vec![CartLine { product_id: pid, qty, discount }],
        payments: p,
    })
    .unwrap()
}

fn line_id(db: &Database, sale_id: i64) -> i64 {
    db.refundable_lines(sale_id).unwrap()[0].sale_item_id
}

fn rl(id: i64, qty: i64) -> RefundLine { RefundLine { sale_item_id: id, qty } }

#[test]
fn partial_refund_restocks_only_what_came_back_and_sale_stays_open_until_empty() {
    let (mut db, pid) = setup();
    let r = sale(&mut db, "k", pid, 3, 0, vec![pay(PaymentMethod::Cash, 3000)]);
    assert_eq!(db.get_product(pid).unwrap().stock, 17);
    let li = line_id(&db, r.sale_id);

    let a = db.refund_items(r.sale_id, &[rl(li, 1)], "one defective").unwrap();
    assert_eq!((a.cash_amount, a.card_amount, a.complete), (1000, 0, false));
    assert_eq!(db.get_product(pid).unwrap().stock, 18);
    let l = &db.refundable_lines(r.sale_id).unwrap()[0];
    assert_eq!((l.refunded_qty, l.remaining_qty(), l.refunded_amount), (1, 2, 1000));
    assert_eq!(db.recent_sales(5).unwrap()[0].status, "completed");

    let b = db.refund_items(r.sale_id, &[rl(li, 2)], "").unwrap();
    assert_eq!((b.cash_amount, b.complete), (2000, true));
    assert_eq!(db.get_product(pid).unwrap().stock, 20);
    assert_eq!(db.recent_sales(5).unwrap()[0].status, "refunded");
    assert!(db.refund_items(r.sale_id, &[rl(li, 1)], "").is_err(), "nothing left");
    assert!(db.refund_sale(r.sale_id, "").is_err());
    db.verify_integrity().unwrap();
}

#[test]
fn refund_sale_after_a_partial_refunds_only_the_rest() {
    let (mut db, pid) = setup();
    let r = sale(&mut db, "k", pid, 4, 0, vec![pay(PaymentMethod::Cash, 4000)]);
    let li = line_id(&db, r.sale_id);
    db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap();
    let rest = db.refund_sale(r.sale_id, "").unwrap();
    assert_eq!((rest.cash_amount, rest.complete), (3000, true));
    assert_eq!(db.get_product(pid).unwrap().stock, 20);
}

#[test]
fn discounted_line_refunds_pro_rata_and_the_pieces_add_up_exactly() {
    let (mut db, pid) = setup();
    // 3 x 1000 - 1 discount = 2999: refunds of 1 unit each must sum to exactly 2999.
    let r = sale(&mut db, "k", pid, 3, 1, vec![pay(PaymentMethod::Cash, 2999)]);
    let li = line_id(&db, r.sale_id);
    let a = db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap().cash_amount;
    let b = db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap().cash_amount;
    let c = db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap().cash_amount;
    assert_eq!((a, b, c), (1000, 1000, 999));
    assert_eq!(a + b + c, 2999);
}

#[test]
fn split_payment_partial_refunds_give_card_back_first_then_cash() {
    let (mut db, pid) = setup();
    let r = sale(&mut db, "k", pid, 2, 0, vec![pay(PaymentMethod::Card, 600), pay(PaymentMethod::Cash, 1400)]);
    let li = line_id(&db, r.sale_id);
    let a = db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap();
    assert_eq!((a.card_amount, a.cash_amount), (600, 400));
    let b = db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap();
    assert_eq!((b.card_amount, b.cash_amount), (0, 1000));
}

#[test]
fn bad_requests_are_rejected_and_change_nothing() {
    let (mut db, pid) = setup();
    let r = sale(&mut db, "k", pid, 2, 0, vec![pay(PaymentMethod::Cash, 2000)]);
    let other = sale(&mut db, "k2", pid, 1, 0, vec![pay(PaymentMethod::Cash, 1000)]);
    let li = line_id(&db, r.sale_id);
    let foreign = line_id(&db, other.sale_id);
    let stock = db.get_product(pid).unwrap().stock;

    assert!(db.refund_items(r.sale_id, &[], "").is_err());
    assert!(db.refund_items(r.sale_id, &[rl(li, 0)], "").is_err());
    assert!(db.refund_items(r.sale_id, &[rl(li, 3)], "").is_err(), "more than was sold");
    assert!(db.refund_items(r.sale_id, &[rl(li, 1), rl(li, 2)], "").is_err(), "duplicates are added together");
    assert!(db.refund_items(r.sale_id, &[rl(foreign, 1)], "").is_err(), "line of another sale");
    assert!(db.refund_items(r.sale_id, &[rl(li, 1), rl(foreign, 1)], "").is_err(), "valid + invalid = nothing happens");
    assert_eq!(db.get_product(pid).unwrap().stock, stock);
    assert_eq!(db.refundable_lines(r.sale_id).unwrap()[0].refunded_qty, 0);
}

#[test]
fn cashier_cannot_refund_partially() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    let pid = db
        .add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 1000, cost: 0, stock: 5, low_stock_threshold: 0 })
        .unwrap();
    let r = sale(&mut db, "k", pid, 2, 0, vec![pay(PaymentMethod::Cash, 2000)]);
    let li = line_id(&db, r.sale_id);
    db.create_user("Cash", "4321", Role::Cashier).unwrap();
    db.logout().unwrap();
    db.login("Cash", "4321").unwrap();
    assert!(matches!(db.refund_items(r.sale_id, &[rl(li, 1)], ""), Err(Error::Forbidden(_))));
    assert!(matches!(db.refundable_lines(r.sale_id), Err(Error::Forbidden(_))));
}

#[test]
fn reports_dashboard_and_top_products_are_net_of_partial_refunds() {
    let (mut db, pid) = setup();
    let r = sale(&mut db, "k", pid, 3, 0, vec![pay(PaymentMethod::Cash, 3000)]); // revenue 3000, profit 1800
    let li = line_id(&db, r.sale_id);
    db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap(); // -1000 revenue, -600 profit

    let day = &db.period_report(Grain::Day, 1).unwrap()[0];
    assert_eq!((day.sales, day.revenue, day.profit, day.cash, day.refunded), (1, 2000, 1200, 2000, 1000));
    let d = db.dashboard().unwrap();
    assert_eq!((d.today_revenue, d.today_profit, d.month_revenue), (2000, 1200, 2000));
    let top = &db.top_products(7, 5).unwrap()[0];
    assert_eq!((top.qty, top.revenue, top.profit), (2, 2000, 1200));
}

#[test]
fn shift_expected_cash_deducts_partial_cash_refunds() {
    let (mut db, pid) = setup();
    db.open_shift(5000).unwrap();
    let r = sale(&mut db, "k", pid, 2, 0, vec![pay(PaymentMethod::Cash, 2000)]);
    let li = line_id(&db, r.sale_id);
    db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap();
    let s = db.close_shift(6000).unwrap();
    assert_eq!((s.cash_sales, s.cash_refunds, s.expected_cash, s.difference), (2000, 1000, 6000, 0));
}

#[test]
fn audit_log_distinguishes_partial_from_complete_refunds() {
    let (mut db, pid) = setup();
    let r = sale(&mut db, "k", pid, 2, 0, vec![pay(PaymentMethod::Cash, 2000)]);
    let li = line_id(&db, r.sale_id);
    db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap();
    db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap();
    let rows = rusqlite_rows(&db);
    assert_eq!(rows, vec!["sale_partially_refunded".to_string(), "sale_refunded".to_string()]);
}

fn rusqlite_rows(db: &Database) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("copy.db");
    db.backup_to(&p).unwrap();
    let c = rusqlite::Connection::open(&p).unwrap();
    let mut st = c.prepare("SELECT action FROM audit_log WHERE action LIKE 'sale_%refunded' ORDER BY id").unwrap();
    let v = st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(|r| r.unwrap()).collect();
    v
}

#[test]
fn v6_database_with_a_full_refund_upgrades_and_then_allows_several_refunds() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("v6.db");
    {
        let c = rusqlite::Connection::open(&p).unwrap();
        for m in [
            include_str!("../migrations/001_init.sql"),
            include_str!("../migrations/002_shifts_refunds.sql"),
            include_str!("../migrations/003_settings.sql"),
            include_str!("../migrations/004_users.sql"),
            include_str!("../migrations/005_recovery.sql"),
            include_str!("../migrations/006_currency.sql"),
        ] {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            "INSERT INTO products (id,sku,name,price,cost,stock) VALUES (1,'A','A',1000,400,10);
             INSERT INTO sales (id,receipt_no,idempotency_key,total,paid,change_given,status) VALUES (1,'R00000001','old',1000,1000,0,'refunded');
             INSERT INTO sale_items (sale_id,product_id,name,unit_price,unit_cost,qty,discount,line_total) VALUES (1,1,'A',1000,400,1,0,1000);
             INSERT INTO payments (sale_id,method,amount) VALUES (1,'cash',1000);
             INSERT INTO refunds (sale_id,cash_amount,card_amount,reason) VALUES (1,1000,0,'old refund');
             PRAGMA user_version = 6;",
        )
        .unwrap();
    }
    let mut db = Database::open(&p).unwrap();
    assert_eq!(db.schema_version().unwrap(), 11);
    db.verify_integrity().unwrap();
    let r = sale(&mut db, "new", 1, 2, 0, vec![pay(PaymentMethod::Cash, 2000)]);
    let li = line_id(&db, r.sale_id);
    db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap();
    db.refund_items(r.sale_id, &[rl(li, 1)], "").unwrap();
    let day = &db.period_report(Grain::Day, 1).unwrap()[0];
    assert_eq!(day.refunded, 1000 + 2000, "the old refund row survived the table rebuild");
    db.verify_integrity().unwrap();
}
