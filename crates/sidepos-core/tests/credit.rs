use sidepos_core::customers::NewCustomer;
use sidepos_core::model::*;
use sidepos_core::refunds::RefundLine;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn setup() -> (Database, i64, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let pid = db
        .add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 1000, cost: 400, stock: 50, low_stock_threshold: 1 })
        .unwrap();
    let cid = db.add_customer(&NewCustomer { name: "Ahmed".into(), phone: "0550 11 22 33".into(), ..Default::default() }).unwrap();
    (db, pid, cid)
}

fn req(key: &str, pid: i64, qty: i64, pays: Vec<PaymentInput>) -> CheckoutRequest {
    CheckoutRequest {
        idempotency_key: key.into(),
        lines: vec![CartLine { product_id: pid, qty, discount: 0 }],
        payments: pays,
    }
}
fn cash(a: i64) -> PaymentInput { PaymentInput { method: PaymentMethod::Cash, amount: a } }
fn card(a: i64) -> PaymentInput { PaymentInput { method: PaymentMethod::Card, amount: a } }

fn owes(db: &Database, cid: i64) -> i64 { db.get_customer(cid).unwrap().balance }

#[test]
fn full_credit_sale_adds_debt_takes_stock_and_needs_no_payment() {
    let (mut db, pid, cid) = setup();
    let r = db.checkout_on_credit(req("k1", pid, 3, vec![]), cid, 3000).unwrap();
    assert_eq!((r.total, r.paid, r.change), (3000, 0, 0));
    assert_eq!(owes(&db, cid), 3000);
    assert_eq!(db.get_product(pid).unwrap().stock, 47);
    assert_eq!(db.movement_sum(pid).unwrap(), 47 + 0); // ledger still explains stock
    let rc = db.get_receipt(r.sale_id).unwrap();
    assert_eq!((rc.credit, rc.customer.as_deref()), (3000, Some("Ahmed")));
    assert!(rc.to_text(40).contains("ON CREDIT") && rc.to_text(40).contains("Ahmed"));
    let s = db.recent_sales(5).unwrap();
    assert_eq!((s[0].credit, s[0].customer.as_deref()), (3000, Some("Ahmed")));
}

#[test]
fn part_paid_now_part_on_account() {
    let (mut db, pid, cid) = setup();
    db.checkout_on_credit(req("k", pid, 5, vec![cash(2000)]), cid, 3000).unwrap();
    assert_eq!(owes(&db, cid), 3000);
    // the card portion works too
    db.checkout_on_credit(req("k2", pid, 2, vec![card(500)]), cid, 1500).unwrap();
    assert_eq!(owes(&db, cid), 4500);
}

#[test]
fn payments_plus_credit_must_equal_the_total_exactly() {
    let (mut db, pid, cid) = setup();
    for (pays, credit) in [(vec![cash(1000)], 500), (vec![], 1500), (vec![cash(500)], 400)] {
        let e = db.checkout_on_credit(req("bad", pid, 2, pays), cid, credit).unwrap_err();
        assert!(matches!(e, Error::Invalid(_)), "{e}");
    }
    assert!(db.checkout_on_credit(req("z", pid, 2, vec![cash(2000)]), cid, 0).is_err(), "credit 0 is just a normal sale");
    // nothing was written by the failures
    assert_eq!(db.sales_count().unwrap(), 0);
    assert_eq!(owes(&db, cid), 0);
    assert_eq!(db.get_product(pid).unwrap().stock, 50);
}

#[test]
fn credit_limit_is_enforced_including_existing_debt() {
    let (mut db, pid, _) = setup();
    let cid = db.add_customer(&NewCustomer { name: "Limit".into(), credit_limit: Some(5000), ..Default::default() }).unwrap();
    db.checkout_on_credit(req("a", pid, 4, vec![]), cid, 4000).unwrap();
    let e = db.checkout_on_credit(req("b", pid, 2, vec![]), cid, 2000).unwrap_err();
    assert!(e.to_string().contains("credit limit exceeded"), "{e}");
    assert_eq!(owes(&db, cid), 4000);
    // exactly reaching the limit is fine
    db.checkout_on_credit(req("c", pid, 1, vec![]), cid, 1000).unwrap();
    assert_eq!(owes(&db, cid), 5000);
}

#[test]
fn retrying_a_credit_sale_does_not_double_the_debt() {
    let (mut db, pid, cid) = setup();
    let a = db.checkout_on_credit(req("same", pid, 2, vec![]), cid, 2000).unwrap();
    let b = db.checkout_on_credit(req("same", pid, 2, vec![]), cid, 2000).unwrap();
    assert!(b.already_existed);
    assert_eq!(a.sale_id, b.sale_id);
    assert_eq!(owes(&db, cid), 2000);
}

#[test]
fn hidden_or_unknown_customers_cannot_be_charged() {
    let (mut db, pid, cid) = setup();
    db.set_customer_active(cid, false).unwrap();
    assert!(db.checkout_on_credit(req("a", pid, 1, vec![]), cid, 1000).is_err());
    assert!(matches!(db.checkout_on_credit(req("b", pid, 1, vec![]), 999, 1000), Err(Error::NotFound(_))));
    assert!(db.list_customers("", false).unwrap().is_empty());
    assert_eq!(db.list_customers("", true).unwrap().len(), 1);
}

#[test]
fn payments_reduce_debt_but_cannot_exceed_it() {
    let (mut db, pid, cid) = setup();
    db.checkout_on_credit(req("k", pid, 5, vec![]), cid, 5000).unwrap();
    assert_eq!(db.receive_payment(cid, 2000, PaymentMethod::Cash, "first").unwrap(), 3000);
    assert_eq!(db.receive_payment(cid, 3000, PaymentMethod::Card, "").unwrap(), 0);
    assert!(db.receive_payment(cid, 1, PaymentMethod::Cash, "").is_err(), "nothing left to pay");
    assert!(db.receive_payment(cid, 0, PaymentMethod::Cash, "").is_err());
    assert_eq!(owes(&db, cid), 0);
    let st = db.customer_statement(cid).unwrap();
    assert_eq!(st.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["sale", "payment", "payment"]);
    assert_eq!(st.iter().map(|e| e.balance_after).collect::<Vec<_>>(), [5000, 3000, 0]);
    assert_eq!(st[1].note, "first");
    assert!(st[0].receipt_no.is_some());
}

#[test]
fn cash_debt_payments_count_in_the_shift_and_card_ones_do_not() {
    let (mut db, pid, cid) = setup();
    db.checkout_on_credit(req("k", pid, 6, vec![]), cid, 6000).unwrap();
    db.open_shift(10_000).unwrap();
    db.checkout(req("c", pid, 1, vec![cash(1000)])).unwrap(); // normal cash sale
    db.checkout_on_credit(req("d", pid, 2, vec![]), cid, 2000).unwrap(); // credit sale: no cash
    db.receive_payment(cid, 1500, PaymentMethod::Cash, "").unwrap();
    db.receive_payment(cid, 2500, PaymentMethod::Card, "").unwrap();
    let s = db.close_shift(12_500).unwrap();
    assert_eq!(s.cash_sales, 1000);
    assert_eq!(s.debt_cash, 1500);
    assert_eq!(s.expected_cash, 10_000 + 1000 + 1500);
    assert_eq!(s.difference, 0);
}

#[test]
fn refunding_a_credit_sale_cancels_debt_first_not_cash() {
    let (mut db, pid, cid) = setup();
    // total 4000: 1000 cash now, 3000 on account
    let r = db.checkout_on_credit(req("k", pid, 4, vec![cash(1000)]), cid, 3000).unwrap();
    let li = db.refundable_lines(r.sale_id).unwrap()[0].sale_item_id;
    // refund 2 of 4 units = 2000: all of it comes off the debt
    let f = db.refund_items(r.sale_id, &[RefundLine { sale_item_id: li, qty: 2 }], "").unwrap();
    assert_eq!((f.credit_amount, f.cash_amount, f.card_amount), (2000, 0, 0));
    assert_eq!(owes(&db, cid), 1000);
    // refund the remaining 2: 1000 cancels the rest of the debt, 1000 goes back as cash
    let f = db.refund_sale(r.sale_id, "").unwrap();
    assert_eq!((f.credit_amount, f.cash_amount, f.complete), (1000, 1000, true));
    assert_eq!(owes(&db, cid), 0);
    assert_eq!(db.get_product(pid).unwrap().stock, 50);
}

#[test]
fn refund_after_the_debt_was_paid_returns_money_instead_of_negative_debt() {
    let (mut db, pid, cid) = setup();
    let r = db.checkout_on_credit(req("k", pid, 3, vec![]), cid, 3000).unwrap();
    db.receive_payment(cid, 3000, PaymentMethod::Cash, "").unwrap();
    let f = db.refund_sale(r.sale_id, "").unwrap();
    assert_eq!((f.credit_amount, f.cash_amount), (0, 3000));
    assert_eq!(owes(&db, cid), 0, "debt never goes negative");
    // partly paid: 1000 still owed, refund of 3000 cancels 1000 and returns 2000
    let r = db.checkout_on_credit(req("k2", pid, 3, vec![]), cid, 3000).unwrap();
    db.receive_payment(cid, 2000, PaymentMethod::Cash, "").unwrap();
    let f = db.refund_sale(r.sale_id, "").unwrap();
    assert_eq!((f.credit_amount, f.cash_amount), (1000, 2000));
    assert_eq!(owes(&db, cid), 0);
}

#[test]
fn ledger_always_equals_credit_given_minus_payments_and_refunds() {
    let (mut db, pid, cid) = setup();
    let a = db.checkout_on_credit(req("a", pid, 4, vec![cash(500)]), cid, 3500).unwrap();
    db.checkout_on_credit(req("b", pid, 2, vec![]), cid, 2000).unwrap();
    db.receive_payment(cid, 1200, PaymentMethod::Cash, "").unwrap();
    let li = db.refundable_lines(a.sale_id).unwrap()[0].sale_item_id;
    db.refund_items(a.sale_id, &[RefundLine { sale_item_id: li, qty: 1 }], "").unwrap();
    let st = db.customer_statement(cid).unwrap();
    let sum: i64 = st.iter().map(|e| e.amount).sum();
    assert_eq!(sum, owes(&db, cid));
    assert_eq!(sum, 3500 + 2000 - 1200 - 1000);
}

#[test]
fn ledger_cannot_be_edited_or_deleted_even_with_raw_sql() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("pos.db");
    let cid;
    {
        let mut db = Database::open(&p).unwrap();
        db.create_user("Amine", "1234", Role::Owner).unwrap();
        db.login("Amine", "1234").unwrap();
        let pid = db
            .add_product(NewProduct { sku: "S".into(), barcode: None, name: "P".into(), price: 1000, cost: 0, stock: 5, low_stock_threshold: 0 })
            .unwrap();
        cid = db.add_customer(&NewCustomer { name: "Karim".into(), ..Default::default() }).unwrap();
        db.open_shift(0).unwrap();
        db.checkout_on_credit(req("k", pid, 1, vec![]), cid, 1000).unwrap();
    }
    let c = rusqlite::Connection::open(&p).unwrap();
    assert!(c.execute("DELETE FROM customer_ledger", []).is_err());
    assert!(c.execute("UPDATE customer_ledger SET amount = 1", []).is_err());
    let sum: i64 = c.query_row("SELECT SUM(amount) FROM customer_ledger WHERE customer_id = ?1", [cid], |r| r.get(0)).unwrap();
    assert_eq!(sum, 1000);
}

#[test]
fn adjustments_are_owner_only_need_a_reason_and_never_go_below_zero() {
    let (mut db, pid, cid) = setup();
    db.checkout_on_credit(req("k", pid, 5, vec![]), cid, 5000).unwrap();
    assert!(db.adjust_debt(cid, -1000, "  ").is_err());
    assert!(db.adjust_debt(cid, 0, "x").is_err());
    assert!(db.adjust_debt(cid, -6000, "too much").is_err());
    assert_eq!(db.adjust_debt(cid, -1000, "write-off").unwrap(), 4000);
    assert_eq!(db.adjust_debt(cid, 250, "forgot an item").unwrap(), 4250);
    assert_eq!(db.customer_statement(cid).unwrap().last().unwrap().note, "forgot an item");
}

#[test]
fn customer_details_validation() {
    let (mut db, _, cid) = setup();
    assert!(db.add_customer(&NewCustomer { name: "  ".into(), ..Default::default() }).is_err());
    assert!(db.add_customer(&NewCustomer { name: "X".into(), credit_limit: Some(-1), ..Default::default() }).is_err());
    // same phone twice is refused, empty phones are fine
    assert!(db.add_customer(&NewCustomer { name: "Other".into(), phone: "0550 11 22 33".into(), ..Default::default() }).is_err());
    db.add_customer(&NewCustomer { name: "NoPhone1".into(), ..Default::default() }).unwrap();
    db.add_customer(&NewCustomer { name: "NoPhone2".into(), ..Default::default() }).unwrap();
    // two people can share a name
    db.add_customer(&NewCustomer { name: "Ahmed".into(), phone: "0661".into(), ..Default::default() }).unwrap();
    db.update_customer(cid, &NewCustomer { name: "Ahmed B.".into(), phone: "0550 11 22 33".into(), note: "regular".into(), credit_limit: Some(10_000) }).unwrap();
    let c = db.get_customer(cid).unwrap();
    assert_eq!((c.name.as_str(), c.note.as_str(), c.credit_limit), ("Ahmed B.", "regular", Some(10_000)));
    // search by name (case-insensitive, Unicode) and by phone
    db.add_customer(&NewCustomer { name: "Élodie".into(), ..Default::default() }).unwrap();
    db.add_customer(&NewCustomer { name: "أحمد".into(), phone: "0770".into(), ..Default::default() }).unwrap();
    assert_eq!(db.list_customers("élo", false).unwrap().len(), 1);
    assert_eq!(db.list_customers("ÉLO", false).unwrap().len(), 1);
    assert_eq!(db.list_customers("أحمد", false).unwrap().len(), 1);
    assert_eq!(db.list_customers("0550", false).unwrap()[0].id, cid);
}

#[test]
fn debt_report_lists_only_debtors_biggest_first_with_a_csv_total() {
    let (mut db, pid, a) = setup();
    let b = db.add_customer(&NewCustomer { name: "Bilal".into(), ..Default::default() }).unwrap();
    let c = db.add_customer(&NewCustomer { name: "Chérif".into(), ..Default::default() }).unwrap();
    db.checkout_on_credit(req("1", pid, 2, vec![]), a, 2000).unwrap();
    db.checkout_on_credit(req("2", pid, 5, vec![]), b, 5000).unwrap();
    db.checkout_on_credit(req("3", pid, 1, vec![]), c, 1000).unwrap();
    db.receive_payment(c, 1000, PaymentMethod::Cash, "").unwrap(); // cleared
    db.set_customer_active(b, false).unwrap(); // hidden customers still appear while they owe
    let rep = db.debt_report().unwrap();
    assert_eq!(rep.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Bilal", "Ahmed"]);
    assert_eq!(rep.total, 7000);
    let csv = String::from_utf8(db.export_debts_csv(sidepos_core::csvio::CsvFormat::EXCEL_FR).unwrap()).unwrap();
    assert!(csv.contains("Bilal;") && csv.contains("TOTAL;;70,00"), "{csv}");
}

#[test]
fn roles_can_only_do_what_they_are_allowed_to() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("boss", "1234", Role::Owner).unwrap();
    db.login("boss", "1234").unwrap();
    let pid = db.add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 1000, cost: 1, stock: 9, low_stock_threshold: 0 }).unwrap();
    let cid = db.add_customer(&NewCustomer { name: "C".into(), ..Default::default() }).unwrap();
    db.checkout_on_credit(req("seed", pid, 2, vec![]), cid, 2000).unwrap();
    db.create_user("mgr", "2222", Role::Manager).unwrap();
    db.create_user("cash", "3333", Role::Cashier).unwrap();

    db.login("cash", "3333").unwrap();
    assert!(matches!(db.checkout_on_credit(req("x", pid, 1, vec![]), cid, 1000), Err(Error::Forbidden(_))));
    assert!(matches!(db.add_customer(&NewCustomer { name: "N".into(), ..Default::default() }), Err(Error::Forbidden(_))));
    assert!(matches!(db.adjust_debt(cid, -1, "x"), Err(Error::Forbidden(_))));
    assert!(matches!(db.debt_report(), Err(Error::Forbidden(_))));
    // a cashier may look customers up and take a payment at the till
    assert_eq!(db.list_customers("", false).unwrap().len(), 1);
    assert_eq!(db.receive_payment(cid, 500, PaymentMethod::Cash, "").unwrap(), 1500);

    db.login("mgr", "2222").unwrap();
    db.checkout_on_credit(req("y", pid, 1, vec![]), cid, 1000).unwrap();
    db.add_customer(&NewCustomer { name: "N".into(), ..Default::default() }).unwrap();
    assert_eq!(db.debt_report().unwrap().total, 2500);
    assert!(matches!(db.adjust_debt(cid, -1, "x"), Err(Error::Forbidden(_))), "only the owner may write debt off");

    db.login("boss", "1234").unwrap();
    assert!(db.adjust_debt(cid, -500, "gift").is_ok());
}

#[test]
fn period_report_and_csv_show_credit_so_revenue_adds_up() {
    use sidepos_core::reports::Grain;
    let mut db = Database::open_in_memory().unwrap();
    let pid = db.add_product(NewProduct { sku: "A".into(), barcode: None, name: "A".into(), price: 1000, cost: 400, stock: 50, low_stock_threshold: 0 }).unwrap();
    let cid = db.add_customer(&NewCustomer { name: "Ahmed".into(), ..Default::default() }).unwrap();
    db.checkout(CheckoutRequest { idempotency_key: "a".into(), lines: vec![CartLine { product_id: pid, qty: 2, discount: 0 }], payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 2000 }] }).unwrap();
    db.checkout_on_credit(
        CheckoutRequest { idempotency_key: "b".into(), lines: vec![CartLine { product_id: pid, qty: 3, discount: 0 }], payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: 500 }] },
        cid,
        2500,
    )
    .unwrap();
    let d = &db.period_report(Grain::Day, 1).unwrap()[0];
    assert_eq!((d.revenue, d.cash, d.card, d.credit), (5000, 2500, 0, 2500));
    assert_eq!(d.revenue, d.cash + d.card + d.credit);
    let csv = String::from_utf8(db.export_summary_csv(Grain::Day, sidepos_core::csvio::CsvFormat::STANDARD).unwrap()).unwrap();
    assert!(csv.lines().next().unwrap().contains("credit"), "{csv}");
    let today = db.period_report(Grain::Day, 1).unwrap()[0].period.clone();
    let sales = String::from_utf8(db.export_sales_csv(&today, &today, sidepos_core::csvio::CsvFormat::STANDARD).unwrap()).unwrap();
    assert!(sales.lines().next().unwrap().contains("credit") && sales.contains("25.00"), "{sales}");
}
