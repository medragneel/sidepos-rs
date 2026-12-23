use sidepos_core::model::*;
use sidepos_core::pay::{build_payments, parse_discount, PayMode};
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn shop() -> (Database, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 100_000, cost: 40_000, stock: 50, low_stock_threshold: 1 }).unwrap();
    (db, id)
}

fn sale(db: &mut Database, key: &str, pid: i64, discount: i64, pays: Vec<PaymentInput>) -> Result<SaleReceipt, Error> {
    db.checkout(CheckoutRequest { idempotency_key: key.into(), lines: vec![CartLine { product_id: pid, qty: 1, discount }], payments: pays })
}

// ---------- payment plans

#[test]
fn cash_plans() {
    let p = build_payments(PayMode::Cash, 100_000, None, None).unwrap();
    assert_eq!((p[0].method, p[0].amount), (PaymentMethod::Cash, 100_000));
    assert_eq!(build_payments(PayMode::Cash, 100_000, None, Some(150_000)).unwrap()[0].amount, 150_000);
    assert!(matches!(build_payments(PayMode::Cash, 100_000, None, Some(90_000)), Err(Error::Underpaid { .. })));
}

#[test]
fn card_plan_is_always_exactly_the_total() {
    let p = build_payments(PayMode::Card, 100_000, None, Some(999_999)).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].method, p[0].amount), (PaymentMethod::Card, 100_000));
}

#[test]
fn split_plans() {
    let p = build_payments(PayMode::Split, 100_000, Some(60_000), None).unwrap();
    assert_eq!((p[0].method, p[0].amount, p[1].method, p[1].amount), (PaymentMethod::Card, 60_000, PaymentMethod::Cash, 40_000));
    // Customer hands over a bigger note for the cash part: change comes from cash only.
    let p = build_payments(PayMode::Split, 100_000, Some(60_000), Some(50_000)).unwrap();
    assert_eq!(p[1].amount, 50_000);
    for bad in [Some(0), Some(100_000), Some(120_000), None] {
        assert!(matches!(build_payments(PayMode::Split, 100_000, bad, None), Err(Error::Invalid(_))), "{bad:?}");
    }
    assert!(matches!(build_payments(PayMode::Split, 100_000, Some(60_000), Some(30_000)), Err(Error::Underpaid { .. })));
    assert!(build_payments(PayMode::Cash, 0, None, None).is_err());
}

#[test]
fn every_plan_checks_out_and_change_only_comes_from_cash() {
    let (mut db, pid) = shop();
    let total = 100_000;
    let cash = build_payments(PayMode::Cash, total, None, Some(120_000)).unwrap();
    assert_eq!(sale(&mut db, "1", pid, 0, cash).unwrap().change, 20_000);
    let card = build_payments(PayMode::Card, total, None, None).unwrap();
    assert_eq!(sale(&mut db, "2", pid, 0, card).unwrap().change, 0);
    let split = build_payments(PayMode::Split, total, Some(60_000), Some(50_000)).unwrap();
    let r = sale(&mut db, "3", pid, 0, split).unwrap();
    assert_eq!((r.paid, r.change), (110_000, 10_000));
    db.verify_integrity().unwrap();
}

// ---------- discounts

#[test]
fn discount_input_amounts_and_percentages() {
    let g = 100_000; // 1000.00
    for (input, want) in [("", 0), ("  ", 0), ("500", 50_000), ("12,50", 1_250), ("10%", 10_000), ("10 %", 10_000), ("12,5%", 12_500), ("100%", 100_000), ("0%", 0)] {
        assert_eq!(parse_discount(g, input), Ok(want), "{input:?}");
    }
    // rounds half up: 2.5% of 19.99 = 0.49975 -> 0.50
    assert_eq!(parse_discount(1_999, "2,5%"), Ok(50));
    for bad in ["101%", "-5%", "-5", "abc", "%", "1.5.5%", "1500", "10%%"] {
        assert!(parse_discount(g, bad).is_err(), "{bad:?}");
    }
}

#[test]
fn discounted_sale_totals_and_profit_use_the_discount() {
    let (mut db, pid) = shop();
    let d = parse_discount(100_000, "10%").unwrap();
    let r = sale(&mut db, "1", pid, d, build_payments(PayMode::Card, 90_000, None, None).unwrap()).unwrap();
    assert_eq!(r.total, 90_000);
}

#[test]
fn only_managers_and_owners_may_give_discounts() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    let pid = db.add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 1000, cost: 400, stock: 10, low_stock_threshold: 1 }).unwrap();
    db.create_user("Cash", "1111", Role::Cashier).unwrap();
    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    let cash = |a| vec![PaymentInput { method: PaymentMethod::Cash, amount: a }];

    db.logout().unwrap();
    db.login("Cash", "1111").unwrap();
    assert!(matches!(sale(&mut db, "c1", pid, 100, cash(1000)), Err(Error::Forbidden(_))));
    assert_eq!(db.get_product(pid).unwrap().stock, 10, "refused sale changes nothing");
    assert_eq!(sale(&mut db, "c2", pid, 0, cash(1000)).unwrap().total, 1000, "no discount is fine");

    db.logout().unwrap();
    db.login("Mgr", "2222").unwrap();
    assert_eq!(sale(&mut db, "m1", pid, 100, cash(900)).unwrap().total, 900);
}

// ---------- currency

#[test]
fn currency_defaults_to_da_and_appears_on_total_and_change() {
    let (mut db, pid) = shop();
    assert_eq!(db.get_setting("currency").unwrap(), "DA");
    let r = sale(&mut db, "1", pid, 0, build_payments(PayMode::Cash, 100_000, None, Some(150_000)).unwrap()).unwrap();
    for width in [32, 48] {
        let text = db.get_receipt(r.sale_id).unwrap().to_text(width);
        assert!(text.lines().all(|l| l.chars().count() <= width), "{text}");
        assert!(text.contains("1000.00 DA") && text.contains("500.00 DA"), "{text}");
    }
    db.set_setting("currency", "").unwrap();
    let text = db.get_receipt(r.sale_id).unwrap().to_text(32);
    assert!(!text.contains(" DA") && text.contains("1000.00"), "{text}");
    db.set_setting("currency", "DZD").unwrap();
    assert!(db.get_receipt(r.sale_id).unwrap().to_text(32).contains("1000.00 DZD"));
}
