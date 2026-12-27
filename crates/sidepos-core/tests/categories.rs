use sidepos_core::categories::CategoryFilter;
use sidepos_core::csvio::{CsvFormat, ImportOptions, RowAction};
use sidepos_core::model::*;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn np(sku: &str, name: &str) -> NewProduct {
    NewProduct { sku: sku.into(), barcode: None, name: name.into(), price: 1000, cost: 500, stock: 5, low_stock_threshold: 1 }
}

fn names(v: Vec<Product>) -> Vec<String> { v.into_iter().map(|p| p.name).collect() }

#[test]
fn categories_are_unique_ignoring_case_and_whitespace_and_validated() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.add_category("  Boissons   froides ").unwrap();
    assert_eq!(db.list_categories().unwrap()[0].name, "Boissons froides");
    assert!(db.add_category("boissons FROIDES").is_err());
    assert!(db.add_category("   ").is_err());
    assert!(db.add_category(&"x".repeat(41)).is_err());
    db.add_category("Épicerie").unwrap();
    assert!(db.rename_category(id, "épicerie").is_err(), "clashes with another category");
    db.rename_category(id, "Boissons").unwrap();
    db.rename_category(id, "BOISSONS").unwrap(); // renaming to a different case of itself is fine
    assert!(matches!(db.rename_category(999, "Z"), Err(Error::NotFound(_))));
}

#[test]
fn filter_by_category_uncategorized_and_all_combined_with_search() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.add_product(np("A", "Coca")).unwrap();
    let b = db.add_product(np("B", "Cafe")).unwrap();
    let c = db.add_product(np("C", "Savon")).unwrap();
    let drinks = db.add_category("Boissons").unwrap();
    db.set_product_category(a, Some(drinks)).unwrap();
    db.set_product_category(b, Some(drinks)).unwrap();
    assert_eq!(names(db.search_products_in("", CategoryFilter::Only(drinks)).unwrap()), ["Cafe", "Coca"]);
    assert_eq!(names(db.search_products_in("", CategoryFilter::Uncategorized).unwrap()), ["Savon"]);
    assert_eq!(names(db.search_products_in("", CategoryFilter::All).unwrap()).len(), 3);
    assert_eq!(names(db.search_products_in("ca", CategoryFilter::Only(drinks)).unwrap()), ["Cafe", "Coca"]);
    assert_eq!(names(db.search_products_in("sav", CategoryFilter::Only(drinks)).unwrap()), Vec::<String>::new());
    assert_eq!(db.get_product(c).unwrap().category_id, None);
    assert_eq!(db.list_categories().unwrap()[0].products, 2);
    // Clearing and reassigning.
    db.set_product_category(a, None).unwrap();
    assert_eq!(db.list_categories().unwrap()[0].products, 1);
    assert!(db.set_product_category(a, Some(12345)).is_err());
    assert!(db.set_product_category(9999, Some(drinks)).is_err());
}

#[test]
fn deleting_a_category_keeps_the_products() {
    let mut db = Database::open_in_memory().unwrap();
    let p = db.add_product(np("A", "Coca")).unwrap();
    let cat = db.add_category("Boissons").unwrap();
    db.set_product_category(p, Some(cat)).unwrap();
    db.delete_category(cat).unwrap();
    assert!(db.list_categories().unwrap().is_empty());
    let got = db.get_product(p).unwrap();
    assert_eq!((got.name.as_str(), got.category_id), ("Coca", None));
    assert!(db.delete_category(cat).is_err());
    db.verify_integrity().unwrap();
}

#[test]
fn only_staff_with_product_rights_can_change_categories_but_everyone_can_read_them() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    let cat = db.add_category("Boissons").unwrap();
    db.create_user("Cash", "4321", Role::Cashier).unwrap();
    db.logout().unwrap();
    db.login("Cash", "4321").unwrap();
    assert_eq!(db.list_categories().unwrap().len(), 1);
    assert!(db.search_products_in("", CategoryFilter::Only(cat)).is_ok());
    assert!(matches!(db.add_category("X"), Err(Error::Forbidden(_))));
    assert!(matches!(db.rename_category(cat, "Y"), Err(Error::Forbidden(_))));
    assert!(matches!(db.delete_category(cat), Err(Error::Forbidden(_))));
    assert!(matches!(db.set_product_category(1, None), Err(Error::Forbidden(_))));
}

#[test]
fn csv_import_creates_categories_and_assigns_them() {
    let mut db = Database::open_in_memory().unwrap();
    let csv = "sku;nom;prix;catégorie\r\nA;Coca;100;Boissons\r\nB;Jus;120;boissons\r\nC;Savon;80;Hygiène\r\nD;Sel;50;\r\n";
    let rep = db.import_products(csv.as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!((rep.added, rep.errors), (4, 0), "{:#?}", rep.rows);
    assert!(rep.ignored_columns.is_empty());
    let cats = db.list_categories().unwrap();
    assert_eq!(cats.iter().map(|c| (c.name.as_str(), c.products)).collect::<Vec<_>>(), [("Boissons", 2), ("Hygiène", 1)]);
    assert_eq!(db.find_by_barcode("D").unwrap().unwrap().category_id, None);
}

#[test]
fn csv_reimport_changes_category_only_when_given_and_never_clears_it() {
    let mut db = Database::open_in_memory().unwrap();
    db.import_products(b"sku;name;price;category\nA;Coca;100;Boissons\n", ImportOptions::default()).unwrap();
    // Same data again: unchanged.
    let same = db.import_products(b"sku;name;price;category\nA;Coca;100;Boissons\n", ImportOptions::default()).unwrap();
    assert_eq!((same.unchanged, same.updated), (1, 0));
    // Blank cell: not provided, so the category stays.
    let blank = db.import_products(b"sku;name;price;category\nA;Coca;100;\n", ImportOptions::default()).unwrap();
    assert_eq!(blank.unchanged, 1);
    let cat_of = |db: &Database| db.find_by_barcode("A").unwrap().unwrap().category_id;
    assert!(cat_of(&db).is_some());
    // A file without the column at all leaves categories alone as well.
    db.import_products(b"sku;name;price\nA;Coca;100\n", ImportOptions::default()).unwrap();
    assert!(cat_of(&db).is_some());
    // A different category moves the product.
    let moved = db.import_products(b"sku;name;price;category\nA;Coca;100;Soda\n", ImportOptions::default()).unwrap();
    assert_eq!(moved.updated, 1);
    let names: Vec<_> = db.list_categories().unwrap().into_iter().map(|c| (c.name, c.products)).collect();
    assert_eq!(names, [("Boissons".to_string(), 0), ("Soda".to_string(), 1)]);
}

#[test]
fn import_preview_does_not_create_categories_and_bad_names_are_row_errors() {
    let mut db = Database::open_in_memory().unwrap();
    let long = "y".repeat(50);
    let csv = format!("sku;name;price;category\nA;Coca;100;Boissons\nB;Jus;100;{long}\n");
    let prev = db.preview_product_import(csv.as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!((prev.added, prev.errors), (1, 1));
    assert!(matches!(prev.rows[1].action, RowAction::Error(ref m) if m.contains("category")), "{:?}", prev.rows[1]);
    assert!(db.list_categories().unwrap().is_empty(), "preview must leave no trace");
}

#[test]
fn export_includes_the_category_and_round_trips() {
    let mut db = Database::open_in_memory().unwrap();
    let p = db.add_product(np("A", "Coca")).unwrap();
    let cat = db.add_category("Boissons").unwrap();
    db.set_product_category(p, Some(cat)).unwrap();
    db.add_product(np("B", "Savon")).unwrap();
    let out = db.export_products_csv(CsvFormat::STANDARD).unwrap();
    let t = String::from_utf8(out[3..].to_vec()).unwrap();
    assert!(t.lines().any(|l| l.starts_with("A,") && l.ends_with(",yes,Boissons,,,default")), "{t}");
    assert!(t.lines().any(|l| l.starts_with("B,") && l.ends_with(",yes,,,,default")), "{t}");
    let mut fresh = Database::open_in_memory().unwrap();
    fresh.import_products(&out, ImportOptions::default()).unwrap();
    let c = fresh.list_categories().unwrap();
    assert_eq!((c[0].name.as_str(), c[0].products), ("Boissons", 1));
}

#[test]
fn v8_database_upgrades_and_existing_products_start_uncategorized() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("v8.db");
    {
        let c = rusqlite::Connection::open(&p).unwrap();
        for m in [
            include_str!("../migrations/001_init.sql"), include_str!("../migrations/002_shifts_refunds.sql"),
            include_str!("../migrations/003_settings.sql"), include_str!("../migrations/004_users.sql"),
            include_str!("../migrations/005_recovery.sql"), include_str!("../migrations/006_currency.sql"),
            include_str!("../migrations/007_partial_refunds.sql"), include_str!("../migrations/008_audit_append_only.sql"),
        ] { c.execute_batch(m).unwrap(); }
        c.execute_batch("INSERT INTO products (sku,name,price,stock) VALUES ('A','Old',100,3); PRAGMA user_version = 8;").unwrap();
    }
    let db = Database::open(&p).unwrap();
    assert_eq!(db.schema_version().unwrap(), 14);
    let old = db.search_products_in("", CategoryFilter::Uncategorized).unwrap();
    assert_eq!(names(old), ["Old"]);
    db.verify_integrity().unwrap();
}
