use sidepos_core::csvio::CsvFormat;
use sidepos_core::model::*;
use sidepos_core::refunds::RefundLine;
use sidepos_core::reports::CategoryRow;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn product(db: &mut Database, sku: &str, price: i64, cost: i64, cat: Option<i64>) -> i64 {
    let id = db.add_product(NewProduct { sku: sku.into(), barcode: None, name: sku.into(), price, cost, stock: 100, low_stock_threshold: 0 }).unwrap();
    if cat.is_some() { db.set_product_category(id, cat).unwrap(); }
    id
}

fn sell(db: &mut Database, key: &str, lines: &[(i64, i64)]) -> SaleReceipt {
    let total: i64 = lines.iter().map(|(p, q)| db.get_product(*p).unwrap().price * q).sum();
    db.checkout(CheckoutRequest {
        idempotency_key: key.into(),
        lines: lines.iter().map(|(p, q)| CartLine { product_id: *p, qty: *q, discount: 0 }).collect(),
        payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: total }],
    })
    .unwrap()
}

fn row(name: Option<&str>, qty: i64, revenue: i64, profit: i64) -> CategoryRow {
    CategoryRow { category: name.map(String::from), qty, revenue, profit }
}

fn setup() -> (Database, i64, i64, i64, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let drinks = db.add_category("Boissons").unwrap();
    let soap = db.add_category("Hygiène").unwrap();
    let coca = product(&mut db, "coca", 100, 60, Some(drinks));
    let jus = product(&mut db, "jus", 200, 120, Some(drinks));
    let savon = product(&mut db, "savon", 500, 300, Some(soap));
    let divers = product(&mut db, "divers", 50, 10, None);
    (db, coca, jus, savon, divers)
}

#[test]
fn groups_by_category_with_uncategorized_and_orders_by_revenue() {
    let (mut db, coca, jus, savon, divers) = setup();
    sell(&mut db, "k1", &[(coca, 3), (jus, 1), (savon, 1), (divers, 2)]);
    sell(&mut db, "k2", &[(coca, 1)]);
    let d = db.local_today().unwrap();
    assert_eq!(
        db.category_report(&d, &d).unwrap(),
        vec![
            row(Some("Boissons"), 5, 600, 240),  // 4*100 + 200 ; profit 4*40 + 80
            row(Some("Hygiène"), 1, 500, 200),
            row(None, 2, 100, 80),
        ]
    );
}

#[test]
fn partial_refunds_reduce_it_and_full_refunds_remove_the_sale() {
    let (mut db, coca, _jus, savon, _) = setup();
    let a = sell(&mut db, "k1", &[(coca, 4)]);
    let b = sell(&mut db, "k2", &[(savon, 2)]);
    let d = db.local_today().unwrap();
    let li = db.refundable_lines(a.sale_id).unwrap()[0].sale_item_id;
    db.refund_items(a.sale_id, &[RefundLine { sale_item_id: li, qty: 1 }], "").unwrap();
    assert_eq!(
        db.category_report(&d, &d).unwrap(),
        vec![row(Some("Hygiène"), 2, 1000, 400), row(Some("Boissons"), 3, 300, 120)]
    );
    db.refund_sale(b.sale_id, "").unwrap();
    assert_eq!(db.category_report(&d, &d).unwrap(), vec![row(Some("Boissons"), 3, 300, 120)]);
}

#[test]
fn follows_the_products_current_category_and_deleted_categories_become_none() {
    let (mut db, coca, _, savon, _) = setup();
    sell(&mut db, "k", &[(coca, 1), (savon, 1)]);
    let d = db.local_today().unwrap();
    let soap = db.list_categories().unwrap().into_iter().find(|c| c.name == "Hygiène").unwrap().id;
    db.set_product_category(coca, Some(soap)).unwrap();
    assert_eq!(db.category_report(&d, &d).unwrap(), vec![row(Some("Hygiène"), 2, 600, 240)]);
    db.delete_category(soap).unwrap();
    assert_eq!(db.category_report(&d, &d).unwrap(), vec![row(None, 2, 600, 240)]);
}

#[test]
fn respects_the_date_range_and_validates_it() {
    let (mut db, coca, ..) = setup();
    sell(&mut db, "k", &[(coca, 1)]);
    assert!(db.category_report("2000-01-01", "2000-12-31").unwrap().is_empty());
    assert!(db.category_report("soon", "2000-12-31").is_err());
}

#[test]
fn csv_has_a_total_row_and_labels_uncategorized() {
    let (mut db, coca, _, savon, divers) = setup();
    sell(&mut db, "k", &[(coca, 1), (savon, 1), (divers, 1)]);
    let d = db.local_today().unwrap();
    let bytes = db.export_category_csv(&d, &d, CsvFormat::EXCEL_FR).unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        ["category;units;revenue;profit", "Hygiène;1;5,00;2,00", "Boissons;1;1,00;0,40", "(none);1;0,50;0,40", "TOTAL;3;6,50;2,80"]
    );
}

#[test]
fn only_staff_with_report_rights_can_see_it() {
    let (mut db, ..) = setup();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    db.create_user("Cash", "4321", Role::Cashier).unwrap();
    assert!(db.category_report("2000-01-01", "2100-01-01").is_ok());
    db.logout().unwrap();
    db.login("Cash", "4321").unwrap();
    assert!(matches!(db.category_report("2000-01-01", "2100-01-01"), Err(Error::Forbidden(_))));
    assert!(matches!(db.export_category_csv("2000-01-01", "2100-01-01", CsvFormat::STANDARD), Err(Error::Forbidden(_))));
}
