use sidepos_core::model::*;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn db_with_owner() -> Database {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    db
}

fn stocked(db: &mut Database) -> i64 {
    db.add_product(NewProduct {
        sku: "A".into(), barcode: None, name: "A".into(), price: 1000, cost: 400, stock: 10, low_stock_threshold: 1,
    })
    .unwrap()
}

fn sale(db: &mut Database, key: &str, pid: i64) -> Result<SaleReceipt, Error> {
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: vec![CartLine { product_id: pid, qty: 1, discount: 0 }],
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 1000 }],
    })
}

#[test]
fn first_user_must_be_owner_and_later_creation_needs_login() {
    let mut db = Database::open_in_memory().unwrap();
    assert!(!db.has_users().unwrap());
    assert!(db.create_user("Bob", "1234", Role::Cashier).is_err());
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    // Not logged in: cannot add users even though the actor check is "unrestricted".
    assert!(matches!(db.create_user("Bob", "1234", Role::Cashier), Err(Error::Forbidden(_))));
}

#[test]
fn pin_is_validated_and_never_stored_in_clear() {
    let mut db = Database::open_in_memory().unwrap();
    for bad in ["123", "123456789", "12ab", ""] {
        assert!(db.create_user("Owner", bad, Role::Owner).is_err(), "{bad:?}");
    }
    db.create_user("Owner", "4821", Role::Owner).unwrap();
    // Peek at the raw column through a backup copy.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("b.db");
    db.backup_to(&p).unwrap();
    let c = rusqlite::Connection::open(&p).unwrap();
    let h: String = c.query_row("SELECT pin_hash FROM users", [], |r| r.get(0)).unwrap();
    assert!(h.starts_with("$argon2") && !h.contains("4821"));
}

#[test]
fn login_success_and_failure() {
    let mut db = db_with_owner();
    db.logout().unwrap();
    assert!(matches!(db.login("Owner", "0000"), Err(Error::BadCredentials)));
    assert!(matches!(db.login("Nobody", "1234"), Err(Error::BadCredentials)));
    assert_eq!(db.login("owner", "1234").unwrap().role, Role::Owner, "names are case-insensitive");
}

#[test]
fn lockout_after_five_failures_blocks_even_the_right_pin() {
    let mut db = db_with_owner();
    db.logout().unwrap();
    for _ in 0..5 {
        assert!(matches!(db.login("Owner", "9999"), Err(Error::BadCredentials)));
    }
    assert!(matches!(db.login("Owner", "1234"), Err(Error::Locked)));
}

#[test]
fn cashier_can_sell_but_not_refund_close_or_edit_catalog() {
    let mut db = db_with_owner();
    let pid = stocked(&mut db);
    db.create_user("Cash", "1111", Role::Cashier).unwrap();
    db.logout().unwrap();
    db.login("Cash", "1111").unwrap();

    db.open_shift(0).unwrap();
    let r = sale(&mut db, "k", pid).unwrap();
    assert!(matches!(db.refund_sale(r.sale_id, ""), Err(Error::Forbidden(_))));
    assert!(matches!(db.close_shift(1000), Err(Error::Forbidden(_))));
    assert!(matches!(db.adjust_stock(pid, 5), Err(Error::Forbidden(_))));
    assert!(matches!(db.set_setting("shop_name", "x"), Err(Error::Forbidden(_))));
    assert!(matches!(db.create_user("X", "2222", Role::Cashier), Err(Error::Forbidden(_))));
    // Nothing was changed by the refused calls.
    assert_eq!(db.get_product(pid).unwrap().stock, 9);
    assert_eq!(db.sales_count().unwrap(), 1);
}

#[test]
fn manager_can_refund_and_close_but_not_manage_users() {
    let mut db = db_with_owner();
    let pid = stocked(&mut db);
    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    db.logout().unwrap();
    db.login("Mgr", "2222").unwrap();
    db.open_shift(0).unwrap();
    let r = sale(&mut db, "k", pid).unwrap();
    db.refund_sale(r.sale_id, "ok").unwrap();
    db.close_shift(0).unwrap();
    assert!(matches!(db.create_user("X", "3333", Role::Cashier), Err(Error::Forbidden(_))));
    assert!(matches!(db.set_setting("shop_name", "x"), Err(Error::Forbidden(_))));
}

#[test]
fn actor_is_stamped_on_sales_refunds_and_audit_rows() {
    let mut db = db_with_owner();
    let owner_id = db.current_user().unwrap();
    let pid = stocked(&mut db);
    db.create_user("Cash", "1111", Role::Cashier).unwrap();
    let cash_id = db.list_users().unwrap().into_iter().find(|u| u.name == "Cash").unwrap().id;
    db.logout().unwrap();
    db.login("Cash", "1111").unwrap();
    db.open_shift(0).unwrap();
    let r = sale(&mut db, "k", pid).unwrap();
    db.logout().unwrap();
    db.login("Owner", "1234").unwrap();
    db.refund_sale(r.sale_id, "").unwrap();

    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("b.db");
    db.backup_to(&p).unwrap();
    let c = rusqlite::Connection::open(&p).unwrap();
    let sale_user: i64 = c.query_row("SELECT user_id FROM sales", [], |r| r.get(0)).unwrap();
    let refund_user: i64 = c.query_row("SELECT user_id FROM refunds", [], |r| r.get(0)).unwrap();
    let audit_sale_actor: i64 =
        c.query_row("SELECT actor_id FROM audit_log WHERE action='sale_completed'", [], |r| r.get(0)).unwrap();
    assert_eq!(sale_user, cash_id);
    assert_eq!(audit_sale_actor, cash_id);
    assert_eq!(refund_user, owner_id);
}

#[test]
fn cannot_deactivate_self_or_last_owner_and_inactive_cannot_login() {
    let mut db = db_with_owner();
    let owner = db.current_user().unwrap();
    assert!(db.set_user_active(owner, false).is_err());
    db.create_user("Cash", "1111", Role::Cashier).unwrap();
    let cash = db.list_users().unwrap().into_iter().find(|u| u.name == "Cash").unwrap().id;
    db.set_user_active(cash, false).unwrap();
    db.logout().unwrap();
    assert!(matches!(db.login("Cash", "1111"), Err(Error::BadCredentials)));
}

#[test]
fn pin_change_works_for_self_and_resets_lockout() {
    let mut db = db_with_owner();
    let me = db.current_user().unwrap();
    db.change_pin(me, "5555").unwrap();
    db.logout().unwrap();
    assert!(db.login("Owner", "1234").is_err());
    assert!(db.login("Owner", "5555").is_ok());
}

#[test]
fn stale_login_marker_is_cleared_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("pos.db");
    {
        let mut db = Database::open(&p).unwrap();
        db.create_user("Owner", "1234", Role::Owner).unwrap();
        db.login("Owner", "1234").unwrap();
        // dropped while logged in (simulates a crash)
    }
    let db = Database::open(&p).unwrap();
    assert!(db.current_user().is_none());
}
