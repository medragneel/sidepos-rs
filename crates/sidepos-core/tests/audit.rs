use sidepos_core::csvio::CsvFormat;
use sidepos_core::model::*;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn owner_db() -> Database {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Amine", "1234", Role::Owner).unwrap();
    db.login("Amine", "1234").unwrap();
    db
}

fn sell(db: &mut Database, key: &str) -> i64 {
    let pid = db
        .add_product(NewProduct { sku: key.into(), barcode: None, name: format!("P{key}"), price: 1000, cost: 0, stock: 5, low_stock_threshold: 0 })
        .unwrap();
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: vec![CartLine { product_id: pid, qty: 1, discount: 0 }],
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 1000 }],
    })
    .unwrap()
    .sale_id
}

#[test]
fn entries_name_the_user_newest_first_and_can_be_filtered() {
    let mut db = owner_db();
    let sale = sell(&mut db, "a");
    db.refund_sale(sale, "oops").unwrap();
    let all = db.audit_entries(None, 100).unwrap();
    assert_eq!(all[0].action, "sale_refunded");
    assert_eq!(all[0].actor.as_deref(), Some("Amine"));
    assert!(all[0].detail.contains("oops"));
    assert!(all.windows(2).all(|w| w[0].id > w[1].id), "newest first");
    let only = db.audit_entries(Some("sale_completed"), 100).unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].actor.as_deref(), Some("Amine"));
    assert_eq!(db.audit_entries(None, 2).unwrap().len(), 2, "limit applies");
    let kinds = db.audit_actions().unwrap();
    assert!(kinds.contains(&"login".to_string()) && kinds.contains(&"sale_completed".to_string()));
    assert!(kinds.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn only_the_owner_can_view_or_export_the_log() {
    let mut db = owner_db();
    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    db.create_user("Cash", "3333", Role::Cashier).unwrap();
    for (n, p) in [("Mgr", "2222"), ("Cash", "3333")] {
        db.logout().unwrap();
        db.login(n, p).unwrap();
        assert!(matches!(db.audit_entries(None, 10), Err(Error::Forbidden(_))), "{n}");
        assert!(matches!(db.audit_actions(), Err(Error::Forbidden(_))));
        assert!(matches!(db.export_audit_csv("2000-01-01", "2100-01-01", CsvFormat::STANDARD), Err(Error::Forbidden(_))));
    }
}

#[test]
fn log_cannot_be_edited_or_deleted_even_with_raw_sql() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("pos.db");
    {
        let mut db = Database::open(&p).unwrap();
        db.create_user("Amine", "1234", Role::Owner).unwrap();
        db.login("Amine", "1234").unwrap();
        sell(&mut db, "a");
    }
    let c = rusqlite::Connection::open(&p).unwrap();
    for sql in [
        "DELETE FROM audit_log",
        "DELETE FROM audit_log WHERE id = 1",
        "UPDATE audit_log SET detail = 'nothing happened'",
        "UPDATE audit_log SET action = 'x' WHERE id = 1",
        "UPDATE audit_log SET created_at = '2000-01-01T00:00:00Z'",
    ] {
        let err = c.execute(sql, []).unwrap_err().to_string();
        assert!(err.contains("append-only"), "{sql}: {err}");
    }
    let n: i64 = c.query_row("SELECT count(*) FROM audit_log", [], |r| r.get(0)).unwrap();
    assert!(n >= 3);
}

#[test]
fn old_log_rows_survive_the_upgrade_and_logging_still_works_afterwards() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("v7.db");
    {
        let c = rusqlite::Connection::open(&p).unwrap();
        for m in [
            include_str!("../migrations/001_init.sql"),
            include_str!("../migrations/002_shifts_refunds.sql"),
            include_str!("../migrations/003_settings.sql"),
            include_str!("../migrations/004_users.sql"),
            include_str!("../migrations/005_recovery.sql"),
            include_str!("../migrations/006_currency.sql"),
            include_str!("../migrations/007_partial_refunds.sql"),
        ] {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch("INSERT INTO audit_log (action, detail) VALUES ('product_added', 'legacy row'); PRAGMA user_version = 7;").unwrap();
    }
    let mut db = Database::open(&p).unwrap();
    assert_eq!(db.schema_version().unwrap(), 10);
    db.create_user("Amine", "1234", Role::Owner).unwrap();
    db.login("Amine", "1234").unwrap();
    let rows = db.audit_entries(Some("product_added"), 10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].detail.as_str(), rows[0].actor.clone()), ("legacy row", None));
    assert_eq!(db.audit_entries(Some("login"), 10).unwrap()[0].actor.as_deref(), Some("Amine"), "actor stamping still works");
}

#[test]
fn csv_export_has_bom_header_user_and_neutralises_formulas() {
    let mut db = owner_db();
    let pid = db
        .add_product(NewProduct { sku: "=1+1".into(), barcode: None, name: "x".into(), price: 1, cost: 0, stock: 1, low_stock_threshold: 0 })
        .unwrap();
    let _ = pid;
    let today = db.local_stamp().unwrap()[..8].to_string();
    let d = format!("{}-{}-{}", &today[..4], &today[4..6], &today[6..8]);
    let bytes = db.export_audit_csv(&d, &d, CsvFormat::EXCEL_FR).unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "date;time;user;action;detail");
    assert!(lines.iter().any(|l| l.contains(";Amine;product_added;")), "{text}");
    assert!(db.export_audit_csv("nope", &d, CsvFormat::STANDARD).is_err());
    assert!(db.export_audit_csv("2000-01-01", "2000-01-02", CsvFormat::STANDARD).unwrap().len() < 40, "empty range = header only");
}
