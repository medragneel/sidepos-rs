use sidepos_core::model::*;
use sidepos_core::reports::Grain;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn pay(m: PaymentMethod, a: i64) -> Vec<PaymentInput> {
    vec![PaymentInput { method: m, amount: a }]
}

fn setup() -> Database {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(NewProduct { sku: "A".into(), barcode: None, name: "Alpha".into(), price: 1000, cost: 400, stock: 20, low_stock_threshold: 1 }).unwrap();
    let b = db.add_product(NewProduct { sku: "B".into(), barcode: None, name: "Beta".into(), price: 500, cost: 100, stock: 1, low_stock_threshold: 1 }).unwrap();
    let mut go = |key: &str, pid: i64, qty: i64, p: Vec<PaymentInput>| {
        db.checkout(CheckoutRequest {
            idempotency_key: key.into(),
            lines: vec![CartLine { product_id: pid, qty, discount: 0 }],
            payments: p,
        }).unwrap()
    };
    go("1", a, 2, pay(PaymentMethod::Cash, 2000));        // revenue 2000, profit 1200
    go("2", b, 1, pay(PaymentMethod::Card, 500));         // revenue 500,  profit 400
    let r3 = go("3", a, 1, pay(PaymentMethod::Cash, 1500)); // refunded below
    db.refund_sale(r3.sale_id, "").unwrap();
    db
}

#[test]
fn daily_report_excludes_refunded_sales_and_splits_payments() {
    let db = setup();
    let rows = db.period_report(Grain::Day, 30).unwrap();
    assert_eq!(rows.len(), 1);
    let r = &rows[0];
    assert_eq!((r.sales, r.revenue, r.profit), (2, 2500, 1600));
    assert_eq!((r.cash, r.card), (2000, 500));
    assert_eq!(r.refunded, 1000);
}

#[test]
fn monthly_report_matches_daily_totals() {
    let db = setup();
    let m = db.period_report(Grain::Month, 12).unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].period.len(), 7);
    assert_eq!(m[0].revenue, 2500);
}

#[test]
fn top_products_sorted_by_revenue_and_skip_refunds() {
    let db = setup();
    let t = db.top_products(30, 10).unwrap();
    assert_eq!(t.len(), 2);
    assert_eq!((t[0].name.as_str(), t[0].qty, t[0].revenue, t[0].profit), ("Alpha", 2, 2000, 1200));
    assert_eq!(t[1].name, "Beta");
}

#[test]
fn dashboard_numbers() {
    let db = setup();
    let d = db.dashboard().unwrap();
    assert_eq!((d.today_sales, d.today_revenue, d.today_profit), (2, 2500, 1600));
    assert_eq!((d.month_revenue, d.month_profit), (2500, 1600));
    // Alpha: 20 - 2 (sale 1) - 1 + 1 (sale 3, refunded) = 18 left @400; Beta: 0 left @100 (low stock).
    assert_eq!(d.stock_value, 18 * 400);
    assert_eq!(d.low_stock_count, 1);
}

#[test]
fn empty_database_reports_zeroes() {
    let db = Database::open_in_memory().unwrap();
    assert!(db.period_report(Grain::Day, 10).unwrap().is_empty());
    assert!(db.top_products(7, 5).unwrap().is_empty());
    let d = db.dashboard().unwrap();
    assert_eq!((d.today_revenue, d.stock_value, d.low_stock_count), (0, 0, 0));
}

#[test]
fn cashier_cannot_view_reports_but_manager_can() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    db.create_user("Cash", "1111", Role::Cashier).unwrap();
    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    db.logout().unwrap();
    db.login("Cash", "1111").unwrap();
    assert!(matches!(db.dashboard(), Err(Error::Forbidden(_))));
    assert!(matches!(db.period_report(Grain::Day, 5), Err(Error::Forbidden(_))));
    db.logout().unwrap();
    db.login("Mgr", "2222").unwrap();
    assert!(db.dashboard().is_ok());
}

#[test]
fn late_evening_utc_sale_lands_on_the_local_day() {
    // Insert a sale at a fixed UTC time and check the report bucket equals SQLite's own localtime
    // conversion of that timestamp (works on any machine time zone, incl. Algeria UTC+1).
    let mut db = Database::open_in_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.db");
    db.backup_to(&p).unwrap(); // just to get a real file DB for the raw connection below
    drop(db);
    let c = rusqlite::Connection::open(&p).unwrap();
    c.execute(
        "INSERT INTO sales (receipt_no, idempotency_key, total, paid, change_given, created_at)
         VALUES ('R1','k',100,100,0,'2026-03-10T23:30:00.000Z')", []).unwrap();
    let expected: String = c
        .query_row("SELECT strftime('%Y-%m-%d','2026-03-10T23:30:00.000Z','localtime')", [], |r| r.get(0))
        .unwrap();
    drop(c);
    let db = Database::open(&p).unwrap();
    let rows = db.period_report(Grain::Day, 5).unwrap();
    assert_eq!(rows[0].period, expected);
}
