use sidepos_core::customers::NewCustomer;
use sidepos_core::model::*;
use sidepos_core::purchasing::{NewSupplier, PurchaseLineInput, SupplierPay};
use sidepos_core::receipt::{Lang, Row};
use sidepos_core::users::Role;
use sidepos_core::zreport::Z_LABELS;
use sidepos_core::{Database, Error};

fn req(key: &str, pid: i64, qty: i64, pays: Vec<PaymentInput>) -> CheckoutRequest {
    CheckoutRequest { idempotency_key: key.into(), lines: vec![CartLine { product_id: pid, qty, discount: 0 }], payments: pays }
}
fn cash(a: i64) -> PaymentInput { PaymentInput { method: PaymentMethod::Cash, amount: a } }
fn card(a: i64) -> PaymentInput { PaymentInput { method: PaymentMethod::Card, amount: a } }

fn day() -> (Database, i64) {
    let mut db = Database::open_in_memory().unwrap();
    db.set_setting("shop_name", "Epicerie Test").unwrap();
    let pid = db.add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 1190, cost: 400, stock: 100, low_stock_threshold: 0 }).unwrap();
    (db, pid)
}

#[test]
fn closed_shift_report_matches_the_close_summary_and_every_part_adds_up() {
    let (mut db, pid) = day();
    let cid = db.add_customer(&NewCustomer { name: "Ahmed".into(), ..Default::default() }).unwrap();
    let sid = db.add_supplier(&NewSupplier { name: "S".into(), ..Default::default() }).unwrap();
    let po = db.create_purchase(sid, "", &[PurchaseLineInput { product_id: pid, qty: 10, unit_cost: 300 }]).unwrap();
    db.receive_purchase(po, 0, SupplierPay::Cash).unwrap();
    db.open_shift(10_000).unwrap();
    let shift = db.current_shift().unwrap().unwrap().id;
    db.checkout(req("c1", pid, 2, vec![cash(5000)])).unwrap(); // 2380 total, change 2620
    db.checkout(req("c2", pid, 1, vec![card(1190)])).unwrap();
    db.checkout_on_credit(req("c3", pid, 3, vec![cash(500)]), cid, 3070).unwrap(); // 3570 total
    db.receive_payment(cid, 1000, PaymentMethod::Cash, "").unwrap();
    db.receive_payment(cid, 200, PaymentMethod::Card, "").unwrap();
    db.pay_supplier(sid, 700, SupplierPay::Cash, "").unwrap();
    db.pay_supplier(sid, 300, SupplierPay::Bank, "").unwrap();
    let x = db.z_report(shift).unwrap();
    assert!(!x.closed && x.counted_cash.is_none() && x.difference().is_none());
    let close = db.close_shift(14_000).unwrap();
    let z = db.z_report(shift).unwrap();
    assert!(z.closed && z.closed_at.is_some());
    // the fullest report still fits the narrow paper in every language
    for lang in [Lang::En, Lang::Fr] {
        let text = z.to_text(32, lang);
        assert!(text.lines().all(|l| l.chars().count() <= 32), "{lang:?}\n{text}");
        assert!(z.to_text(48, lang).lines().all(|l| l.chars().count() <= 48));
    }
    assert_eq!(x.expected_cash, z.expected_cash, "the live X report and the final Z report agree");
    assert_eq!(z.expected_cash, close.expected_cash);
    assert_eq!(z.difference(), Some(close.difference));
    assert_eq!((z.sales_count, z.sales_total), (3, 2380 + 1190 + 3570));
    assert_eq!((z.cash_sales, z.card_sales, z.credit_sales), (2380 + 500, 1190, 3070));
    assert_eq!((z.debt_cash, z.debt_card, z.supplier_cash, z.supplier_bank), (1000, 200, 700, 300));
    assert_eq!(z.expected_cash, 10_000 + 2880 + 1000 - 700);
    assert_eq!(z.shop_name, "Epicerie Test");
}

#[test]
fn refunds_tax_and_the_printed_text() {
    let (mut db, pid) = day();
    db.set_tax_settings(true, 1900).unwrap();
    db.open_shift(0).unwrap();
    let shift = db.current_shift().unwrap().unwrap().id;
    let r = db.checkout(req("a", pid, 2, vec![cash(2380)])).unwrap();
    db.checkout(req("b", pid, 1, vec![cash(1190)])).unwrap();
    let li = db.refundable_lines(r.sale_id).unwrap()[0].sale_item_id;
    db.refund_items(r.sale_id, &[sidepos_core::refunds::RefundLine { sale_item_id: li, qty: 1 }], "").unwrap();
    let z = db.z_report(shift).unwrap();
    assert_eq!((z.refunds_count, z.refunds_cash), (1, 1190));
    assert_eq!(z.expected_cash, 2380 + 1190 - 1190);
    let text = z.to_text(32, Lang::En);
    assert!(text.contains("X REPORT") && text.contains("Epicerie Test") && text.contains("Expected cash"), "{text}");
    assert!(text.lines().all(|l| l.chars().count() <= 32), "{text}");
    let bytes = z.to_print_bytes(58, Lang::En).unwrap();
    assert!(bytes.starts_with(&[0x1B, 0x40]) && bytes.ends_with(&[0x1D, 0x56, 0x42, 0]));
    // Arabic goes out as a raster image, French as text
    let ar = z.to_print_bytes(80, Lang::Ar).unwrap();
    assert!(ar.windows(4).any(|w| w == [0x1D, 0x76, 0x30, 0x00]), "raster block present");
    assert!(z.to_text(48, Lang::Fr).contains("RAPPORT X"));
}

#[test]
fn an_idle_open_shift_and_unknown_ids() {
    let (mut db, _pid) = day();
    db.open_shift(500).unwrap();
    let id = db.current_shift().unwrap().unwrap().id;
    let z = db.z_report(id).unwrap();
    assert_eq!((z.sales_count, z.expected_cash), (0, 500));
    assert!(z.tax.is_empty());
    assert!(matches!(db.z_report(999), Err(Error::NotFound(_))));
    let l = db.list_shifts(10).unwrap();
    assert_eq!((l.len(), l[0].id, l[0].closed), (1, id, false));
    db.close_shift(500).unwrap();
    assert!(db.list_shifts(10).unwrap()[0].closed);
}

#[test]
fn every_label_has_a_french_and_arabic_translation() {
    for k in Z_LABELS {
        for lang in [Lang::Fr, Lang::Ar] {
            let t = sidepos_core::i18n::tr(lang, k);
            if *k == "TVA" || (*k == "Total HT" && lang == Lang::Fr) { continue; } // same word in this language
            assert_ne!(&t, k, "{k} is not translated to {lang:?}");
        }
    }
}

#[test]
fn only_owner_and_manager_see_it_and_the_drawer_setting_works() {
    let mut db = Database::open_in_memory().unwrap();
    assert!(!db.drawer_kick_enabled().unwrap());
    db.set_drawer_kick(true).unwrap();
    assert!(db.drawer_kick_enabled().unwrap());
    db.create_user("boss", "1234", Role::Owner).unwrap();
    db.login("boss", "1234").unwrap();
    db.open_shift(0).unwrap();
    let id = db.current_shift().unwrap().unwrap().id;
    db.create_user("cash", "3333", Role::Cashier).unwrap();
    db.login("cash", "3333").unwrap();
    assert!(matches!(db.z_report(id), Err(Error::Forbidden(_))));
    assert!(matches!(db.list_shifts(5), Err(Error::Forbidden(_))));
    assert!(matches!(db.set_drawer_kick(false), Err(Error::Forbidden(_))));
    let _ = Row::Rule;
}

#[test]
fn drawer_pulse_goes_to_the_printer_file() {
    let mut db = Database::open_in_memory().unwrap();
    let path = std::env::temp_dir().join(format!("drawer-{}.bin", std::process::id()));
    db.set_print_settings(&path.display().to_string(), 58, Lang::En).unwrap();
    db.print_settings().unwrap().open_drawer().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), sidepos_core::printing::DRAWER_KICK);
    let _ = std::fs::remove_file(&path);
}
