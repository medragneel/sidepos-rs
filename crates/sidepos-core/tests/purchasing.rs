use sidepos_core::csvio::CsvFormat;
use sidepos_core::model::*;
use sidepos_core::purchasing::*;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn setup() -> (Database, i64, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let pid = db
        .add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 1000, cost: 400, stock: 5, low_stock_threshold: 3 })
        .unwrap();
    let sid = db.add_supplier(&NewSupplier { name: "Sarl Alger".into(), phone: "021 00 00 00".into(), note: String::new() }).unwrap();
    (db, pid, sid)
}
fn line(pid: i64, qty: i64, cost: i64) -> PurchaseLineInput { PurchaseLineInput { product_id: pid, qty, unit_cost: cost } }
fn owed(db: &Database, sid: i64) -> i64 { db.get_supplier(sid).unwrap().balance }

#[test]
fn supplier_names_are_unique_and_suppliers_are_hidden_not_deleted() {
    let (mut db, _, sid) = setup();
    assert!(matches!(db.add_supplier(&NewSupplier { name: "  sarl alger ".into(), ..Default::default() }), Err(Error::Invalid(_))));
    assert!(matches!(db.add_supplier(&NewSupplier { name: " ".into(), ..Default::default() }), Err(Error::Invalid(_))));
    db.update_supplier(sid, &NewSupplier { name: "Sarl Alger 2".into(), phone: "1".into(), note: "n".into() }).unwrap();
    assert_eq!(db.get_supplier(sid).unwrap().name, "Sarl Alger 2");
    db.set_supplier_active(sid, false).unwrap();
    assert!(db.list_suppliers("", false).unwrap().is_empty());
    assert_eq!(db.list_suppliers("", true).unwrap().len(), 1);
    assert!(matches!(db.create_purchase(sid, "", &[line(1, 1, 1)]), Err(Error::Invalid(_))));
    db.set_supplier_active(sid, true).unwrap();
    assert_eq!(db.list_suppliers("ALGER", false).unwrap().len(), 1);
}

#[test]
fn draft_validation_and_editing() {
    let (mut db, pid, sid) = setup();
    assert!(matches!(db.create_purchase(sid, "", &[]), Err(Error::Invalid(_))));
    assert!(matches!(db.create_purchase(sid, "", &[line(pid, 0, 1)]), Err(Error::Invalid(_))));
    assert!(matches!(db.create_purchase(sid, "", &[line(pid, 1, -1)]), Err(Error::Invalid(_))));
    assert!(matches!(db.create_purchase(sid, "", &[line(pid, 1, 1), line(pid, 2, 1)]), Err(Error::Invalid(_))));
    let id = db.create_purchase(sid, "first", &[line(pid, 10, 450)]).unwrap();
    let po = db.get_purchase(id).unwrap();
    assert_eq!((po.status.as_str(), po.total, po.number.as_str()), ("draft", 4500, "PO-0001"));
    db.update_purchase(id, sid, "second", &[line(pid, 4, 500)]).unwrap();
    let po = db.get_purchase(id).unwrap();
    assert_eq!((po.lines.len(), po.total, po.note.as_str()), (1, 2000, "second"));
    // a draft changes nothing yet
    assert_eq!(db.get_product(pid).unwrap().stock, 5);
    assert_eq!(owed(&db, sid), 0);
    db.cancel_purchase(id).unwrap();
    assert_eq!(db.get_purchase(id).unwrap().status, "cancelled");
    assert!(matches!(db.update_purchase(id, sid, "", &[line(pid, 1, 1)]), Err(Error::Invalid(_))));
    assert!(matches!(db.receive_purchase(id, 0, SupplierPay::Cash), Err(Error::Invalid(_))));
}

#[test]
fn receiving_adds_stock_sets_cost_and_records_what_we_owe() {
    let (mut db, pid, sid) = setup();
    let id = db.create_purchase(sid, "", &[line(pid, 10, 450)]).unwrap();
    let total = db.receive_purchase(id, 1500, SupplierPay::Bank).unwrap();
    assert_eq!(total, 4500);
    let p = db.get_product(pid).unwrap();
    assert_eq!((p.stock, p.cost), (15, 450));
    assert_eq!(db.movement_sum(pid).unwrap(), 15);
    assert_eq!(owed(&db, sid), 3000);
    let po = db.get_purchase(id).unwrap();
    assert_eq!((po.status.as_str(), po.total), ("received", 4500));
    assert!(po.received_at.is_some());
    let st = db.supplier_statement(sid).unwrap();
    assert_eq!(st.len(), 2);
    assert_eq!((st[0].kind.as_str(), st[0].amount), ("purchase", 4500));
    assert_eq!((st[1].kind.as_str(), st[1].amount, st[1].balance_after), ("payment", -1500, 3000));
    // cannot receive twice, nor pay more than the total
    assert!(matches!(db.receive_purchase(id, 0, SupplierPay::Cash), Err(Error::Invalid(_))));
    let id2 = db.create_purchase(sid, "", &[line(pid, 1, 100)]).unwrap();
    assert!(matches!(db.receive_purchase(id2, 101, SupplierPay::Cash), Err(Error::Invalid(_))));
    assert!(matches!(db.receive_purchase(id2, -1, SupplierPay::Cash), Err(Error::Invalid(_))));
    assert_eq!(db.get_purchase(id2).unwrap().status, "draft", "a refused receive leaves the draft untouched");
    assert_eq!(db.get_product(pid).unwrap().stock, 15);
}

#[test]
fn a_received_order_is_frozen_even_against_raw_sql() {
    let (mut db, pid, sid) = setup();
    let id = db.create_purchase(sid, "", &[line(pid, 2, 100)]).unwrap();
    db.receive_purchase(id, 0, SupplierPay::Cash).unwrap();
    let path = std::env::temp_dir().join(format!("po-frozen-{}.db", std::process::id()));
    db.backup_to(&path).unwrap();
    let c = rusqlite::Connection::open(&path).unwrap();
    assert!(c.execute("UPDATE purchase_orders SET note='x' WHERE id=?1", [id]).is_err());
    assert!(c.execute("DELETE FROM purchase_orders WHERE id=?1", [id]).is_err());
    assert!(c.execute("UPDATE purchase_lines SET qty=99 WHERE order_id=?1", [id]).is_err());
    assert!(c.execute("DELETE FROM purchase_lines WHERE order_id=?1", [id]).is_err());
    assert!(c.execute("UPDATE supplier_ledger SET amount=1", []).is_err());
    assert!(c.execute("DELETE FROM supplier_ledger", []).is_err());
    drop(c);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn paying_a_supplier_cannot_exceed_the_debt() {
    let (mut db, pid, sid) = setup();
    let id = db.create_purchase(sid, "", &[line(pid, 10, 100)]).unwrap();
    db.receive_purchase(id, 0, SupplierPay::Cash).unwrap();
    assert_eq!(owed(&db, sid), 1000);
    assert_eq!(db.pay_supplier(sid, 400, SupplierPay::Cash, "part").unwrap(), 600);
    assert!(matches!(db.pay_supplier(sid, 601, SupplierPay::Cash, ""), Err(Error::Invalid(_))));
    assert!(matches!(db.pay_supplier(sid, 0, SupplierPay::Cash, ""), Err(Error::Invalid(_))));
    assert_eq!(db.pay_supplier(sid, 600, SupplierPay::Bank, "").unwrap(), 0);
    assert!(matches!(db.pay_supplier(sid, 1, SupplierPay::Cash, ""), Err(Error::Invalid(_))));
}

#[test]
fn adjustments_need_a_reason_and_cannot_go_negative() {
    let (mut db, pid, sid) = setup();
    let id = db.create_purchase(sid, "", &[line(pid, 10, 100)]).unwrap();
    db.receive_purchase(id, 0, SupplierPay::Cash).unwrap();
    assert!(matches!(db.adjust_supplier_debt(sid, -100, " "), Err(Error::Invalid(_))));
    assert_eq!(db.adjust_supplier_debt(sid, -300, "discount").unwrap(), 700);
    assert_eq!(db.adjust_supplier_debt(sid, 50, "missed delivery fee").unwrap(), 750);
    assert!(matches!(db.adjust_supplier_debt(sid, -751, "oops"), Err(Error::Invalid(_))));
    assert!(matches!(db.adjust_supplier_debt(sid, 0, "zero"), Err(Error::Invalid(_))));
}

#[test]
fn payables_report_totals_and_csv() {
    let (mut db, pid, sid) = setup();
    let s2 = db.add_supplier(&NewSupplier { name: "Zed".into(), ..Default::default() }).unwrap();
    let _s3 = db.add_supplier(&NewSupplier { name: "Nothing owed".into(), ..Default::default() }).unwrap();
    for (s, cost) in [(sid, 100), (s2, 250)] {
        let id = db.create_purchase(s, "", &[line(pid, 2, cost)]).unwrap();
        db.receive_purchase(id, 0, SupplierPay::Cash).unwrap();
    }
    let r = db.payables_report().unwrap();
    assert_eq!(r.rows.len(), 2);
    assert_eq!(r.total, 700);
    assert_eq!(r.rows[0].name, "Zed", "biggest debt first");
    let csv = String::from_utf8(db.export_payables_csv(CsvFormat::STANDARD).unwrap()).unwrap();
    assert!(csv.contains("TOTAL"));
    assert!(csv.contains("Zed"));
    assert!(!csv.contains("Nothing owed"));
}

#[test]
fn reorder_suggestions_follow_the_low_stock_threshold() {
    let (mut db, pid, _) = setup();
    // stock 5 > threshold 3: nothing to reorder
    assert!(db.reorder_suggestions().unwrap().is_empty());
    db.checkout(CheckoutRequest {
        idempotency_key: "k".into(),
        lines: vec![CartLine { product_id: pid, qty: 3, discount: 0 }],
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 3000 }],
    })
    .unwrap();
    let r = db.reorder_suggestions().unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!((r[0].product.id, r[0].suggested_qty), (pid, 4)); // 3*2 - 2
}

#[test]
fn cash_paid_to_suppliers_comes_out_of_the_shift_drawer() {
    let (mut db, pid, sid) = setup();
    db.open_shift(10_000).unwrap();
    let id = db.create_purchase(sid, "", &[line(pid, 10, 100)]).unwrap();
    db.receive_purchase(id, 300, SupplierPay::Cash).unwrap(); // 300 cash at delivery
    db.pay_supplier(sid, 200, SupplierPay::Cash, "").unwrap();
    db.pay_supplier(sid, 100, SupplierPay::Bank, "").unwrap(); // bank: not from the drawer
    let s = db.close_shift(9_500).unwrap();
    assert_eq!(s.supplier_cash, 500);
    assert_eq!(s.expected_cash, 9_500);
    assert_eq!(s.difference, 0);
}

#[test]
fn roles() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("boss", "1234", Role::Owner).unwrap();
    db.login("boss", "1234").unwrap();
    let pid = db.add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 1000, cost: 1, stock: 1, low_stock_threshold: 0 }).unwrap();
    let sid = db.add_supplier(&NewSupplier { name: "S".into(), ..Default::default() }).unwrap();
    let id = db.create_purchase(sid, "", &[line(pid, 5, 100)]).unwrap();
    db.receive_purchase(id, 0, SupplierPay::Cash).unwrap();
    db.create_user("mgr", "2222", Role::Manager).unwrap();
    db.create_user("cash", "3333", Role::Cashier).unwrap();

    db.login("cash", "3333").unwrap();
    assert!(matches!(db.add_supplier(&NewSupplier { name: "X".into(), ..Default::default() }), Err(Error::Forbidden(_))));
    assert!(matches!(db.create_purchase(sid, "", &[line(pid, 1, 1)]), Err(Error::Forbidden(_))));
    assert!(matches!(db.pay_supplier(sid, 1, SupplierPay::Cash, ""), Err(Error::Forbidden(_))));
    assert!(matches!(db.payables_report(), Err(Error::Forbidden(_))));

    db.login("mgr", "2222").unwrap();
    db.add_supplier(&NewSupplier { name: "X".into(), ..Default::default() }).unwrap();
    let id2 = db.create_purchase(sid, "", &[line(pid, 1, 100)]).unwrap();
    db.receive_purchase(id2, 100, SupplierPay::Cash).unwrap();
    db.pay_supplier(sid, 100, SupplierPay::Bank, "").unwrap();
    assert!(matches!(db.adjust_supplier_debt(sid, -1, "x"), Err(Error::Forbidden(_))));

    db.login("boss", "1234").unwrap();
    assert!(db.adjust_supplier_debt(sid, -1, "x").is_ok());
}
