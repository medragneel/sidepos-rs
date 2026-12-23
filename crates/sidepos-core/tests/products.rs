use sidepos_core::model::*;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn np(sku: &str, name: &str, bc: Option<&str>) -> NewProduct {
    NewProduct { sku: sku.into(), barcode: bc.map(String::from), name: name.into(), price: 1000, cost: 400, stock: 10, low_stock_threshold: 2 }
}

fn upd(p: &Product) -> ProductUpdate {
    ProductUpdate {
        sku: p.sku.clone(), barcode: p.barcode.clone(), name: p.name.clone(),
        price: p.price, cost: p.cost, stock: p.stock, low_stock_threshold: p.low_stock_threshold,
    }
}

fn sell(db: &mut Database, key: &str, pid: i64, qty: i64) -> SaleReceipt {
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: vec![CartLine { product_id: pid, qty, discount: 0 }],
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 100_000 }],
    })
    .unwrap()
}

#[test]
fn edit_changes_every_field_and_checkout_uses_the_new_price() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.add_product(np("A", "Coca", Some("111"))).unwrap();
    let p = db.get_product(id).unwrap();
    db.update_product(id, ProductUpdate { sku: " A2 ".into(), barcode: Some("222".into()), name: " Coca 1L ".into(), price: 1500, cost: 700, stock: 10, low_stock_threshold: 4 }).unwrap();
    let q = db.get_product(id).unwrap();
    assert_eq!((q.sku.as_str(), q.barcode.as_deref(), q.name.as_str(), q.price, q.cost, q.low_stock_threshold), ("A2", Some("222"), "Coca 1L", 1500, 700, 4));
    assert!(db.find_by_barcode("111").unwrap().is_none() && db.find_by_barcode("222").unwrap().is_some());
    let r = sell(&mut db, "k", id, 2);
    assert_eq!(r.total, 3000, "new price is used at checkout");
    assert_ne!(p.price, q.price);
}

#[test]
fn old_receipts_keep_their_original_name_and_price_after_an_edit() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.add_product(np("A", "Coca", None)).unwrap();
    let r = sell(&mut db, "k", id, 1);
    let mut u = upd(&db.get_product(id).unwrap());
    u.name = "Renamed".into();
    u.price = 9999;
    db.update_product(id, u).unwrap();
    let rc = db.get_receipt(r.sale_id).unwrap();
    assert_eq!(rc.lines[0].name, "Coca");
    assert_eq!(rc.total, 1000);
}

#[test]
fn stock_edit_writes_an_adjustment_so_the_ledger_still_adds_up() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.add_product(np("A", "Coca", None)).unwrap();
    sell(&mut db, "k", id, 3); // 7 left
    let mut u = upd(&db.get_product(id).unwrap());
    u.stock = 12;
    db.update_product(id, u).unwrap();
    assert_eq!(db.get_product(id).unwrap().stock, 12);
    assert_eq!(db.movement_sum(id).unwrap(), 12, "movements must explain the stock");
    let mut u = upd(&db.get_product(id).unwrap());
    u.stock = 4;
    db.update_product(id, u).unwrap();
    assert_eq!(db.movement_sum(id).unwrap(), 4);
}

#[test]
fn invalid_edits_are_rejected_and_change_nothing() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(np("A", "Coca", Some("111"))).unwrap();
    let b = db.add_product(np("B", "Jus", Some("222"))).unwrap();
    let base = upd(&db.get_product(b).unwrap());
    let bad = [
        ProductUpdate { sku: "A".into(), ..base.clone() },
        ProductUpdate { barcode: Some("111".into()), ..base.clone() },
        ProductUpdate { name: "  ".into(), ..base.clone() },
        ProductUpdate { sku: "".into(), ..base.clone() },
        ProductUpdate { price: -1, ..base.clone() },
        ProductUpdate { cost: -1, ..base.clone() },
        ProductUpdate { stock: -1, ..base.clone() },
        ProductUpdate { low_stock_threshold: -1, ..base.clone() },
    ];
    for (i, u) in bad.into_iter().enumerate() {
        assert!(matches!(db.update_product(b, u), Err(Error::Invalid(_))), "case {i}");
    }
    assert_eq!(db.get_product(b).unwrap().sku, "B");
    assert!(matches!(db.update_product(999, base), Err(Error::NotFound(_))));
    // Keeping its own sku/barcode is of course fine, and a blank barcode clears it.
    let mut keep = upd(&db.get_product(a).unwrap());
    keep.barcode = Some("   ".into());
    db.update_product(a, keep).unwrap();
    assert_eq!(db.get_product(a).unwrap().barcode, None);
    db.verify_integrity().unwrap();
}

#[test]
fn unsold_product_is_deleted_for_good() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.add_product(np("A", "Coca", None)).unwrap();
    let cat = db.add_category("Boissons").unwrap();
    db.set_product_category(id, Some(cat)).unwrap();
    assert_eq!(db.remove_product(id).unwrap(), RemoveOutcome::Deleted);
    assert!(db.get_product(id).is_err());
    assert!(db.list_products(true).unwrap().is_empty());
    // SKU and barcode are free again.
    db.add_product(np("A", "Again", None)).unwrap();
    db.verify_integrity().unwrap();
}

#[test]
fn sold_product_is_archived_then_restorable_and_history_survives() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.add_product(np("A", "Coca", Some("111"))).unwrap();
    let keep = db.add_product(np("B", "Jus", None)).unwrap();
    let r = sell(&mut db, "k", id, 1);
    assert_eq!(db.remove_product(id).unwrap(), RemoveOutcome::Archived);
    assert_eq!(db.search_products("").unwrap().len(), 1, "hidden from checkout search");
    assert!(db.find_by_barcode("111").unwrap().is_none());
    assert_eq!(db.list_products(false).unwrap().len(), 1);
    let all = db.list_products(true).unwrap();
    assert_eq!((all.len(), all[1].active, all[0].id), (2, false, keep), "archived come last");
    assert!(db.checkout(CheckoutRequest {
        idempotency_key: "k2".into(),
        lines: vec![CartLine { product_id: id, qty: 1, discount: 0 }],
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 5000 }],
    }).is_err(), "archived products cannot be sold");
    assert_eq!(db.get_receipt(r.sale_id).unwrap().lines[0].name, "Coca");
    db.refund_sale(r.sale_id, "").unwrap(); // refunds of old sales still work
    db.restore_product(id).unwrap();
    assert_eq!(db.search_products("").unwrap().len(), 2);
    assert!(db.restore_product(id).is_err(), "already active");
    db.verify_integrity().unwrap();
}

#[test]
fn cashier_cannot_edit_remove_or_restore_and_changes_are_audited() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    let id = db.add_product(np("A", "Coca", None)).unwrap();
    let sold = db.add_product(np("S", "Sold", None)).unwrap();
    sell(&mut db, "k", sold, 1);
    let mut u = upd(&db.get_product(id).unwrap());
    u.price = 1200;
    db.update_product(id, u.clone()).unwrap();
    db.update_product(id, u.clone()).unwrap(); // no-op edit leaves no audit row
    db.remove_product(sold).unwrap();
    db.restore_product(sold).unwrap();
    db.remove_product(id).unwrap();
    let kinds: Vec<String> = db.audit_entries(None, 50).unwrap().into_iter().map(|e| e.action).collect();
    for k in ["product_updated", "product_archived", "product_restored", "product_deleted"] {
        assert_eq!(kinds.iter().filter(|a| *a == k).count(), 1, "{k} in {kinds:?}");
    }
    let detail = db.audit_entries(Some("product_updated"), 5).unwrap()[0].detail.clone();
    assert!(detail.contains("price 1000->1200"), "{detail}");

    db.create_user("Cash", "4321", Role::Cashier).unwrap();
    db.logout().unwrap();
    db.login("Cash", "4321").unwrap();
    assert!(matches!(db.update_product(sold, u), Err(Error::Forbidden(_))));
    assert!(matches!(db.remove_product(sold), Err(Error::Forbidden(_))));
    assert!(matches!(db.restore_product(sold), Err(Error::Forbidden(_))));
}

#[test]
fn bulk_remove_deletes_unsold_and_archives_sold_in_one_go() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(np("A", "A", None)).unwrap();
    let b = db.add_product(np("B", "B", None)).unwrap();
    let c = db.add_product(np("C", "C", None)).unwrap();
    let keep = db.add_product(np("K", "Keep", None)).unwrap();
    sell(&mut db, "k", b, 1);
    let rep = db.remove_products(&[a, b, c, a]).unwrap(); // duplicate id counted once
    assert_eq!(rep, BulkRemoveReport { deleted: 2, archived: 1 });
    let left: Vec<String> = db.list_products(true).unwrap().into_iter().map(|p| format!("{}:{}", p.name, p.active)).collect();
    assert_eq!(left, ["Keep:true", "B:false"]);
    assert!(db.get_product(a).is_err() && db.get_product(c).is_err());
    assert_eq!(db.get_product(keep).unwrap().stock, 10);
    let kinds: Vec<String> = db.audit_entries(None, 50).unwrap().into_iter().map(|e| e.action).collect();
    assert_eq!(kinds.iter().filter(|k| *k == "product_deleted").count(), 2);
    assert_eq!(kinds.iter().filter(|k| *k == "products_bulk_removed").count(), 1);
    db.verify_integrity().unwrap();
}

#[test]
fn bulk_remove_is_all_or_nothing() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(np("A", "A", None)).unwrap();
    let b = db.add_product(np("B", "B", None)).unwrap();
    sell(&mut db, "k", b, 1);
    assert!(matches!(db.remove_products(&[a, b, 9999]), Err(Error::NotFound(_))));
    assert!(db.get_product(a).is_ok(), "A must not have been deleted");
    assert!(db.get_product(b).unwrap().active, "B must not have been archived");
    assert_eq!(db.list_products(true).unwrap().len(), 2);
    assert!(matches!(db.remove_products(&[]), Err(Error::Invalid(_))));
}

#[test]
fn bulk_restore_skips_active_products_and_reports_the_count() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(np("A", "A", None)).unwrap();
    let b = db.add_product(np("B", "B", None)).unwrap();
    let c = db.add_product(np("C", "C", None)).unwrap();
    sell(&mut db, "k1", a, 1);
    sell(&mut db, "k2", b, 1);
    db.remove_products(&[a, b]).unwrap();
    assert_eq!(db.restore_products(&[a, b, c]).unwrap(), 2, "c is already active");
    assert_eq!(db.list_products(false).unwrap().len(), 3);
    assert_eq!(db.restore_products(&[a]).unwrap(), 0);
    assert!(db.restore_products(&[]).is_err());
}

#[test]
fn cashier_cannot_bulk_remove_or_restore() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    let a = db.add_product(np("A", "A", None)).unwrap();
    db.create_user("Cash", "4321", Role::Cashier).unwrap();
    db.logout().unwrap();
    db.login("Cash", "4321").unwrap();
    assert!(matches!(db.remove_products(&[a]), Err(Error::Forbidden(_))));
    assert!(matches!(db.restore_products(&[a]), Err(Error::Forbidden(_))));
    assert!(db.get_product(a).is_ok());
}
