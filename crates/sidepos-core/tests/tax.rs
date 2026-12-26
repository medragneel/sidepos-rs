use sidepos_core::csvio::CsvFormat;
use sidepos_core::model::*;
use sidepos_core::tax::{rate_label, tax_in, TaxRow};
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn product(db: &mut Database, sku: &str, price: i64) -> i64 {
    db.add_product(NewProduct { sku: sku.into(), barcode: None, name: sku.into(), price, cost: 0, stock: 50, low_stock_threshold: 0 }).unwrap()
}

fn sell(db: &mut Database, key: &str, lines: &[(i64, i64, i64)]) -> SaleReceipt {
    let total: i64 = lines.iter().map(|(p, q, d)| db.get_product(*p).unwrap().price * q - d).sum();
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: lines.iter().map(|(p, q, d)| CartLine { product_id: *p, qty: *q, discount: *d }).collect(),
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: total }],
    })
    .unwrap()
}

fn today(db: &Database) -> String { db.local_today().unwrap() }

fn row(rate_bp: i64, base_ht: i64, tax: i64, ttc: i64) -> TaxRow { TaxRow { rate_bp, base_ht, tax, ttc } }

#[test]
fn tax_is_extracted_from_the_inclusive_amount_and_rounded_half_up() {
    assert_eq!(tax_in(11900, 1900), 1900); // 119.00 TTC = 100.00 HT + 19.00
    assert_eq!(tax_in(1090, 900), 90);
    assert_eq!(tax_in(1000, 1900), 160); // 840.33 HT -> 840
    assert_eq!(tax_in(11000, 1900), 1756); // 9243.70 HT -> 9244
    assert_eq!(tax_in(1, 1900), 0);
    assert_eq!(tax_in(0, 1900), 0);
    assert_eq!(tax_in(5000, 0), 0);
    assert_eq!(tax_in(-500, 1900), 0, "never negative");
    // HT + tax always adds back to the amount.
    for g in [1, 7, 99, 100, 101, 12345, 99999] {
        for r in [0, 500, 900, 1900, 2500] {
            let t = tax_in(g, r);
            assert!(t >= 0 && t <= g, "{g}@{r}");
        }
    }
    assert_eq!(
        ["19", "9.5", "0", "5.5", "9.05"].map(String::from).to_vec(),
        [1900, 950, 0, 550, 905].map(rate_label).to_vec()
    );
}

#[test]
fn tax_is_off_by_default_and_changes_nothing_on_receipts_or_totals() {
    let mut db = Database::open_in_memory().unwrap();
    let s = db.tax_settings().unwrap();
    assert_eq!((s.enabled, s.default_bp), (false, 1900));
    let a = product(&mut db, "A", 11900);
    let r = sell(&mut db, "k", &[(a, 1, 0)]);
    assert_eq!(r.total, 11900);
    let rc = db.get_receipt(r.sale_id).unwrap();
    assert_eq!(rc.tax, vec![row(0, 11900, 0, 11900)]);
    assert!(!rc.to_text(32).contains("TVA"));
    assert!(!rc.to_text(32).contains("Total HT"));
}

#[test]
fn mixed_rates_split_on_the_receipt_and_add_up_to_the_total() {
    let mut db = Database::open_in_memory().unwrap();
    db.set_tax_settings(true, 1900).unwrap();
    let a = product(&mut db, "A", 11900); // default 19%
    let b = product(&mut db, "B", 1090);
    let c = product(&mut db, "C", 500);
    db.set_product_tax_rate(b, Some(900)).unwrap();
    db.set_product_tax_rate(c, Some(0)).unwrap();
    let r = sell(&mut db, "k", &[(a, 1, 0), (b, 1, 0), (c, 2, 0)]);
    assert_eq!(r.total, 11900 + 1090 + 1000);
    let rc = db.get_receipt(r.sale_id).unwrap();
    assert_eq!(rc.tax, vec![row(1900, 10000, 1900, 11900), row(900, 1000, 90, 1090), row(0, 1000, 0, 1000)]);
    assert_eq!(rc.tax.iter().map(|t| t.ttc).sum::<i64>(), rc.total);
    assert_eq!(rc.tax.iter().map(|t| t.base_ht + t.tax).sum::<i64>(), rc.total);
    let text = rc.to_text(32);
    assert!(text.contains("Total HT") && text.contains("120.00"), "{text}");
    assert!(text.contains("TVA 19%") && text.contains("19.00"), "{text}");
    assert!(text.contains("TVA 9%") && text.contains("0.90"), "{text}");
    assert!(!text.contains("TVA 0%"), "exempt lines get no TVA row");
    assert!(text.find("Total HT").unwrap() < text.find("TOTAL").unwrap());
    for w in [32, 48] {
        assert!(rc.to_text(w).lines().all(|l| l.chars().count() <= w), "width {w}");
    }
    assert!(!rc.to_escpos(32).is_empty());
}

#[test]
fn tax_is_taken_from_the_amount_after_discount() {
    let mut db = Database::open_in_memory().unwrap();
    db.set_tax_settings(true, 1900).unwrap();
    let a = product(&mut db, "A", 11900);
    let r = sell(&mut db, "k", &[(a, 1, 900)]); // pays 110.00
    assert_eq!(r.total, 11000);
    assert_eq!(db.get_receipt(r.sale_id).unwrap().tax, vec![row(1900, 9244, 1756, 11000)]);
}

#[test]
fn the_rate_is_frozen_on_each_sale() {
    let mut db = Database::open_in_memory().unwrap();
    db.set_tax_settings(true, 1900).unwrap();
    let a = product(&mut db, "A", 11900);
    let old = sell(&mut db, "k1", &[(a, 1, 0)]);
    db.set_product_tax_rate(a, Some(900)).unwrap();
    db.set_tax_settings(true, 500).unwrap();
    let mid = sell(&mut db, "k2", &[(a, 1, 0)]);
    db.set_product_tax_rate(a, None).unwrap(); // back to the default, now 5%
    db.set_tax_settings(false, 1900).unwrap();
    let off = sell(&mut db, "k3", &[(a, 1, 0)]);
    assert_eq!(db.get_receipt(old.sale_id).unwrap().tax, vec![row(1900, 10000, 1900, 11900)]);
    assert_eq!(db.get_receipt(mid.sale_id).unwrap().tax, vec![row(900, 10917, 983, 11900)]);
    assert_eq!(db.get_receipt(off.sale_id).unwrap().tax, vec![row(0, 11900, 0, 11900)]);
    let d = today(&db);
    assert_eq!(
        db.tax_report(&d, &d).unwrap(),
        vec![row(1900, 10000, 1900, 11900), row(900, 10917, 983, 11900), row(0, 11900, 0, 11900)]
    );
}

#[test]
fn report_is_net_of_refunds_and_excludes_fully_refunded_sales() {
    let mut db = Database::open_in_memory().unwrap();
    db.set_tax_settings(true, 1900).unwrap();
    let a = product(&mut db, "A", 11900);
    let s1 = sell(&mut db, "k1", &[(a, 2, 0)]);
    let s2 = sell(&mut db, "k2", &[(a, 1, 0)]);
    let d = today(&db);
    assert_eq!(db.tax_report(&d, &d).unwrap(), vec![row(1900, 30000, 5700, 35700)]);
    let li = db.refundable_lines(s1.sale_id).unwrap()[0].sale_item_id;
    db.refund_items(s1.sale_id, &[sidepos_core::refunds::RefundLine { sale_item_id: li, qty: 1 }], "").unwrap();
    assert_eq!(db.tax_report(&d, &d).unwrap(), vec![row(1900, 20000, 3800, 23800)]);
    db.refund_sale(s2.sale_id, "").unwrap();
    assert_eq!(db.tax_report(&d, &d).unwrap(), vec![row(1900, 10000, 1900, 11900)]);
    db.refund_sale(s1.sale_id, "").unwrap();
    assert!(db.tax_report(&d, &d).unwrap().is_empty());
}

#[test]
fn report_respects_the_date_range_and_validates_it() {
    let mut db = Database::open_in_memory().unwrap();
    db.set_tax_settings(true, 1900).unwrap();
    let a = product(&mut db, "A", 11900);
    sell(&mut db, "k", &[(a, 1, 0)]);
    assert!(db.tax_report("2000-01-01", "2000-12-31").unwrap().is_empty());
    assert_eq!(db.tax_report("2000-01-01", &today(&db)).unwrap().len(), 1);
    assert!(db.tax_report("yesterday", &today(&db)).is_err());
}

#[test]
fn receipt_and_report_agree_even_with_awkward_amounts() {
    let mut db = Database::open_in_memory().unwrap();
    db.set_tax_settings(true, 1900).unwrap();
    let prices = [333, 777, 1999, 10, 4567];
    let ids: Vec<i64> = prices.iter().enumerate().map(|(i, p)| product(&mut db, &format!("P{i}"), *p)).collect();
    let lines: Vec<(i64, i64, i64)> = ids.iter().enumerate().map(|(i, id)| (*id, (i as i64) + 1, 0)).collect();
    let r = sell(&mut db, "k", &lines);
    let rc = db.get_receipt(r.sale_id).unwrap();
    let d = today(&db);
    assert_eq!(rc.tax, db.tax_report(&d, &d).unwrap());
    assert_eq!(rc.tax[0].ttc, rc.total);
}

#[test]
fn csv_export_has_a_row_per_rate_and_a_total() {
    let mut db = Database::open_in_memory().unwrap();
    db.set_tax_settings(true, 1900).unwrap();
    let a = product(&mut db, "A", 11900);
    let b = product(&mut db, "B", 1090);
    db.set_product_tax_rate(b, Some(900)).unwrap();
    sell(&mut db, "k", &[(a, 1, 0), (b, 1, 0)]);
    let d = today(&db);
    let bytes = db.export_tax_csv(&d, &d, CsvFormat::EXCEL_FR).unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["rate_percent;base_ht;tva;total_ttc", "19;100,00;19,00;119,00", "9;10,00;0,90;10,90", "TOTAL;110,00;19,90;129,90"]);
    let std = String::from_utf8(db.export_tax_csv(&d, &d, CsvFormat::STANDARD).unwrap()[3..].to_vec()).unwrap();
    assert!(std.lines().any(|l| l == "19,100.00,19.00,119.00"), "{std}");
}

#[test]
fn settings_and_rates_are_validated_audited_and_permissioned() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    let a = product(&mut db, "A", 1000);
    assert!(db.set_tax_settings(true, -1).is_err());
    assert!(db.set_tax_settings(true, 10_001).is_err());
    assert!(db.set_product_tax_rate(a, Some(-5)).is_err());
    assert!(db.set_product_tax_rate(a, Some(10_001)).is_err());
    assert!(matches!(db.set_product_tax_rate(999, Some(900)), Err(Error::NotFound(_))));
    assert_eq!(db.tax_settings().unwrap().default_bp, 1900, "failed changes leave settings alone");
    db.set_tax_settings(true, 900).unwrap();
    db.set_product_tax_rate(a, Some(0)).unwrap();
    assert_eq!(db.get_product(a).unwrap().tax_rate_bp, Some(0));
    db.set_product_tax_rate(a, None).unwrap();
    assert_eq!(db.get_product(a).unwrap().tax_rate_bp, None);
    let kinds: Vec<String> = db.audit_entries(None, 50).unwrap().into_iter().map(|e| e.action).collect();
    assert!(kinds.contains(&"tax_settings_changed".to_string()));
    assert_eq!(kinds.iter().filter(|k| *k == "product_tax_rate_set").count(), 2);

    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    db.create_user("Cash", "3333", Role::Cashier).unwrap();
    db.logout().unwrap();
    db.login("Mgr", "2222").unwrap();
    assert!(matches!(db.set_tax_settings(false, 1900), Err(Error::Forbidden(_))), "settings are owner-only");
    db.set_product_tax_rate(a, Some(900)).unwrap(); // managers manage products
    assert!(db.tax_report("2000-01-01", "2100-01-01").is_ok());
    db.logout().unwrap();
    db.login("Cash", "3333").unwrap();
    assert!(matches!(db.set_product_tax_rate(a, None), Err(Error::Forbidden(_))));
    assert!(matches!(db.tax_report("2000-01-01", "2100-01-01"), Err(Error::Forbidden(_))));
    assert!(matches!(db.export_tax_csv("2000-01-01", "2100-01-01", CsvFormat::STANDARD), Err(Error::Forbidden(_))));
    assert_eq!(db.tax_settings().unwrap().default_bp, 900, "everyone can read the settings");
}

#[test]
fn v9_database_upgrades_with_old_sales_untaxed_and_defaults_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("v9.db");
    {
        let c = rusqlite::Connection::open(&p).unwrap();
        for m in [
            include_str!("../migrations/001_init.sql"), include_str!("../migrations/002_shifts_refunds.sql"),
            include_str!("../migrations/003_settings.sql"), include_str!("../migrations/004_users.sql"),
            include_str!("../migrations/005_recovery.sql"), include_str!("../migrations/006_currency.sql"),
            include_str!("../migrations/007_partial_refunds.sql"), include_str!("../migrations/008_audit_append_only.sql"),
            include_str!("../migrations/009_categories.sql"),
        ] { c.execute_batch(m).unwrap(); }
        c.execute_batch(
            "INSERT INTO products (id,sku,name,price,cost,stock) VALUES (1,'A','A',11900,0,5);
             INSERT INTO sales (id,receipt_no,idempotency_key,total,paid,change_given) VALUES (1,'R00000001','old',11900,11900,0);
             INSERT INTO sale_items (sale_id,product_id,name,unit_price,unit_cost,qty,discount,line_total) VALUES (1,1,'A',11900,0,1,0,11900);
             INSERT INTO payments (sale_id,method,amount) VALUES (1,'cash',11900);
             PRAGMA user_version = 9;",
        ).unwrap();
    }
    let mut db = Database::open(&p).unwrap();
    assert_eq!(db.schema_version().unwrap(), 12);
    let s = db.tax_settings().unwrap();
    assert_eq!((s.enabled, s.default_bp), (false, 1900));
    assert_eq!(db.get_receipt(1).unwrap().tax, vec![row(0, 11900, 0, 11900)]);
    assert_eq!(db.get_product(1).unwrap().tax_rate_bp, None);
    db.set_tax_settings(true, 1900).unwrap();
    let r = sell(&mut db, "new", &[(1, 1, 0)]);
    assert_eq!(db.get_receipt(r.sale_id).unwrap().tax, vec![row(1900, 10000, 1900, 11900)]);
    db.verify_integrity().unwrap();
}
