use sidepos_core::model::*;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};
use std::path::Path;

fn product(sku: &str, stock: i64) -> NewProduct {
    NewProduct { sku: sku.into(), barcode: None, name: format!("Item {sku}"), price: 100, cost: 40, stock, low_stock_threshold: 1 }
}

fn sell(db: &mut Database, key: &str, pid: i64) {
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: vec![CartLine { product_id: pid, qty: 1, discount: 0 }],
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 100 }],
    })
    .unwrap();
}

/// Live DB with one product + one sale, plus a backup of that state, then more changes after it.
fn scenario(dir: &Path) -> (Database, std::path::PathBuf, i64) {
    let mut db = Database::open(dir.join("live.db")).unwrap();
    let a = db.add_product(product("A", 10)).unwrap();
    sell(&mut db, "k1", a);
    let backup = db.backup_auto(dir.join("backups")).unwrap();
    // Changes made AFTER the backup (these must disappear on restore):
    sell(&mut db, "k2", a);
    sell(&mut db, "k3", a);
    db.add_product(product("B", 5)).unwrap();
    (db, backup, a)
}

#[test]
fn restore_rolls_data_back_and_keeps_a_safety_copy_of_the_replaced_data() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, backup, a) = scenario(dir.path());
    assert_eq!(db.sales_count().unwrap(), 3);

    let out = db.restore_from_backup(&backup, dir.path().join("backups")).unwrap();

    assert_eq!(db.sales_count().unwrap(), 1);
    assert_eq!(db.get_product(a).unwrap().stock, 9);
    assert_eq!(db.search_products("").unwrap().len(), 1, "product B was added after the backup");
    db.verify_integrity().unwrap();
    assert_eq!(db.journal_mode().unwrap(), "wal");

    // The safety copy holds the state that was replaced.
    let name = out.safety_copy.file_name().unwrap().to_str().unwrap().to_string();
    assert!(name.starts_with("before-restore-"));
    let safe = Database::open(&out.safety_copy).unwrap();
    assert_eq!(safe.sales_count().unwrap(), 3);
    assert_eq!(safe.search_products("").unwrap().len(), 2);

    // And the restored DB keeps working for new sales.
    sell(&mut db, "k4", a);
    assert_eq!(db.sales_count().unwrap(), 2);
}

#[test]
fn restore_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, backup, _) = scenario(dir.path());
    db.restore_from_backup(&backup, dir.path().join("backups")).unwrap();
    drop(db);
    let db = Database::open(dir.path().join("live.db")).unwrap();
    assert_eq!(db.sales_count().unwrap(), 1);
    db.verify_integrity().unwrap();
}

#[test]
fn bad_files_are_rejected_and_live_data_is_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, _backup, _) = scenario(dir.path());
    let safety = dir.path().join("safety");

    // 1. missing file
    assert!(db.restore_from_backup(dir.path().join("nope.db"), &safety).is_err());
    // 2. not a database at all
    let junk = dir.path().join("junk.db");
    std::fs::write(&junk, b"this is definitely not sqlite, just some text".repeat(100)).unwrap();
    assert!(db.restore_from_backup(&junk, &safety).is_err());
    // 3. a valid SQLite file that is not a sidePos database
    let other = dir.path().join("other.db");
    rusqlite::Connection::open(&other).unwrap().execute_batch("CREATE TABLE t(x); INSERT INTO t VALUES (1);").unwrap();
    assert!(matches!(db.restore_from_backup(&other, &safety), Err(Error::Invalid(_))));

    // Nothing changed, and no safety copy was even created for rejected files.
    assert_eq!(db.sales_count().unwrap(), 3);
    assert!(!safety.exists());
}

#[test]
fn backup_from_a_newer_app_version_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, backup, _) = scenario(dir.path());
    let newer = dir.path().join("newer.db");
    std::fs::copy(&backup, &newer).unwrap();
    rusqlite::Connection::open(&newer).unwrap().execute_batch("PRAGMA user_version = 99;").unwrap();
    let err = db.restore_from_backup(&newer, dir.path().join("safety")).unwrap_err();
    assert!(err.to_string().contains("newer"), "{err}");
    assert_eq!(db.sales_count().unwrap(), 3);
}

#[test]
fn corrupted_backup_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Database::open(dir.path().join("live.db")).unwrap();
    for i in 0..300 {
        db.add_product(product(&format!("S{i}"), 1)).unwrap();
    }
    let backup = db.backup_auto(dir.path().join("backups")).unwrap();
    // Overwrite a block of real data pages (past the header) with junk.
    let mut bytes = std::fs::read(&backup).unwrap();
    assert!(bytes.len() > 20_000);
    for b in &mut bytes[8192..12288] {
        *b = 0xFF;
    }
    let bad = dir.path().join("bad.db");
    std::fs::write(&bad, bytes).unwrap();
    db.add_product(product("LATE", 1)).unwrap();
    assert!(db.restore_from_backup(&bad, dir.path().join("safety")).is_err());
    assert_eq!(db.search_products("LATE").unwrap().len(), 1, "live data must be untouched");
}

#[test]
fn old_schema_backup_is_upgraded_on_restore() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old_v2.db");
    {
        let c = rusqlite::Connection::open(&old).unwrap();
        c.execute_batch(include_str!("../migrations/001_init.sql")).unwrap();
        c.execute_batch(include_str!("../migrations/002_shifts_refunds.sql")).unwrap();
        c.execute_batch(
            "INSERT INTO products (sku,name,price,stock) VALUES ('OLD','Old item',100,7);
             PRAGMA user_version = 2;",
        )
        .unwrap();
    }
    let mut db = Database::open(dir.path().join("live.db")).unwrap();
    db.add_product(product("NEW", 1)).unwrap();
    db.restore_from_backup(&old, dir.path().join("safety")).unwrap();
    assert_eq!(db.schema_version().unwrap(), 11);
    let p = db.search_products("").unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].sku, "OLD");
    db.verify_integrity().unwrap();
    assert!(!db.has_users().unwrap(), "v2 backup has no users: app goes to owner setup");
}

#[test]
fn only_the_owner_can_restore_and_login_is_cleared_afterwards() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Database::open(dir.path().join("live.db")).unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    let backup = db.backup_auto(dir.path().join("backups")).unwrap();
    let safety = dir.path().join("safety");

    db.logout().unwrap();
    db.login("Mgr", "2222").unwrap();
    assert!(matches!(db.restore_from_backup(&backup, &safety), Err(Error::Forbidden(_))));

    db.logout().unwrap();
    db.login("Owner", "1234").unwrap();
    db.restore_from_backup(&backup, &safety).unwrap();
    assert!(db.current_user().is_none(), "restore must end the session");
    // Users came back from the backup, so logging in again works with the backed-up PIN.
    assert!(db.login("Owner", "1234").is_ok());
}

#[test]
fn restoring_the_live_file_onto_itself_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let live = dir.path().join("live.db");
    let mut db = Database::open(&live).unwrap();
    db.add_product(product("A", 1)).unwrap();
    assert!(db.restore_from_backup(&live, dir.path().join("safety")).is_err());
    assert_eq!(db.search_products("").unwrap().len(), 1);
}
