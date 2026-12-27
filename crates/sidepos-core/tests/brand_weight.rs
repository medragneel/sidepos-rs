use sidepos_core::csvio::{CsvFormat, ImportOptions};
use sidepos_core::receipt::Lang;
use sidepos_core::labels::*;
use sidepos_core::model::*;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn prod(db: &mut Database, sku: &str, name: &str) -> i64 {
    db.add_product(NewProduct { sku: sku.into(), barcode: None, name: name.into(), price: 45000, cost: 30000, stock: 5, low_stock_threshold: 1 }).unwrap()
}
fn actions(db: &Database, a: &str) -> usize {
    db.audit_entries(Some(a), 50).unwrap().len()
}

#[test]
fn new_products_have_no_brand_or_weight_and_details_can_be_set_and_cleared() {
    let mut db = Database::open_in_memory().unwrap();
    let id = prod(&mut db, "A", "Café");
    let p = db.get_product(id).unwrap();
    assert_eq!((p.brand.as_str(), p.weight.as_str()), ("", ""));
    db.set_product_details(id, "  Taj  ", " 250 g ").unwrap();
    let p = db.get_product(id).unwrap();
    assert_eq!((p.brand.as_str(), p.weight.as_str()), ("Taj", "250 g"));
    db.set_product_details(id, "", "").unwrap();
    let p = db.get_product(id).unwrap();
    assert_eq!((p.brand.as_str(), p.weight.as_str()), ("", ""));
    assert_eq!(actions(&db, "product_details_set"), 2);
}

#[test]
fn an_unchanged_save_writes_no_audit_row_and_limits_are_enforced() {
    let mut db = Database::open_in_memory().unwrap();
    let id = prod(&mut db, "A", "Café");
    db.set_product_details(id, "Taj", "1 kg").unwrap();
    db.set_product_details(id, "Taj", "1 kg").unwrap();
    assert_eq!(actions(&db, "product_details_set"), 1);
    assert!(matches!(db.set_product_details(id, &"x".repeat(61), ""), Err(Error::Invalid(_))));
    assert!(matches!(db.set_product_details(id, "", &"x".repeat(31)), Err(Error::Invalid(_))));
    assert!(matches!(db.set_product_details(999, "a", "b"), Err(Error::NotFound(_))));
}

#[test]
fn search_matches_brand_and_brands_are_listed_once_sorted() {
    let mut db = Database::open_in_memory().unwrap();
    let (a, b, c) = (prod(&mut db, "A", "Lait"), prod(&mut db, "B", "Yaourt"), prod(&mut db, "C", "Eau"));
    db.set_product_details(a, "Soummam", "1 L").unwrap();
    db.set_product_details(b, "Soummam", "125 g").unwrap();
    db.set_product_details(c, "Amoura", "").unwrap();
    let found: Vec<String> = db.search_products("soum").unwrap().into_iter().map(|p| p.name).collect();
    assert_eq!(found, vec!["Lait", "Yaourt"]);
    assert_eq!(db.list_brands().unwrap(), vec!["Amoura", "Soummam"]);
}

#[test]
fn only_those_who_manage_products_may_edit_details() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("boss", "1234", Role::Owner).unwrap();
    db.login("boss", "1234").unwrap();
    let id = prod(&mut db, "A", "Café");
    db.create_user("cash", "3333", Role::Cashier).unwrap();
    db.login("cash", "3333").unwrap();
    assert!(matches!(db.set_product_details(id, "x", "y"), Err(Error::Forbidden(_))));
}

#[test]
fn csv_round_trips_brand_and_weight_and_blank_cells_do_not_clear() {
    let mut db = Database::open_in_memory().unwrap();
    let csv = "sku;name;price;brand;weight\nA;Café;450;Taj;250 g\nB;Thé;280;;\n";
    let r = db.import_products(csv.as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!((r.added, r.errors), (2, 0));
    let a = db.find_by_barcode("A").unwrap().unwrap();
    assert_eq!((a.brand.as_str(), a.weight.as_str()), ("Taj", "250 g"));
    // Re-import with blank cells for A: nothing changes.
    let r = db.import_products("sku;name;price;brand;weight\nA;Café;450;;\n".as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!((r.updated, r.unchanged), (0, 1));
    assert_eq!(db.get_product(a.id).unwrap().brand, "Taj");
    // A new value updates.
    let r = db.import_products("sku;name;price;brand;weight\nA;Café;450;Taj;500 g\n".as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!(r.updated, 1);
    // Export carries both columns and can be imported again unchanged.
    let out = db.export_products_csv(CsvFormat::EXCEL_FR).unwrap();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(text.contains("brand;weight") && text.contains("Taj;500 g"), "{text}");
    let r = db.import_products(&out, ImportOptions::default()).unwrap();
    assert_eq!((r.added, r.updated, r.errors), (0, 0, 0));
    // Too long values are rejected row by row.
    let long = format!("sku;name;price;brand\nZ;Z;1;{}\n", "b".repeat(61));
    let r = db.import_products(long.as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!(r.errors, 1);
}

#[test]
fn labels_carry_brand_and_weight_in_every_language() {
    let mut db = Database::open_in_memory().unwrap();
    let id = prod(&mut db, "A", "Café moulu");
    db.set_product_details(id, "Taj", "250 g").unwrap();
    let p = db.get_product(id).unwrap();
    let it = LabelItem::from_product(&p, Some("Café".into()), 2);
    assert_eq!((it.brand.as_str(), it.weight.as_str()), ("Taj", "250 g"));
    for lang in [Lang::En, Lang::Fr, Lang::Ar] {
        let st = LabelStyle { shop: "Ma Boutique".into(), tagline: String::new(), currency: "DA".into(), lang };
        for lay in LAYOUTS {
            let pdf = labels_pdf(std::slice::from_ref(&it), *lay, &st).unwrap();
            assert!(pdf.starts_with(b"%PDF"));
        }
    }
    let plain = LabelItem { brand: String::new(), weight: String::new(), ..it.clone() };
    let st = LabelStyle { shop: "S".into(), tagline: String::new(), currency: "DA".into(), lang: Lang::Fr };
    let with = labels_pdf(&[it.clone()], LAYOUTS[0], &st).unwrap();
    let without = labels_pdf(&[plain], LAYOUTS[0], &st).unwrap();
    assert_ne!(with, without, "brand and weight must change the drawing");
    let tx = labels_escpos(&[it], 80, "DA").unwrap();
    assert!(tx.windows(4).any(|w| w == b"Taj "), "thermal label shows the brand");
}

#[test]
fn tva_column_round_trips_and_blank_cells_leave_the_rate_alone() {
    let mut db = Database::open_in_memory().unwrap();
    let csv = "sku;name;price;tva\nA;Pain;50;9\nB;Café;450;19%\nC;Livre;300;0\nD;Divers;100;9,5\nE;Autre;100;\n";
    let r = db.import_products(csv.as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!((r.added, r.errors), (5, 0));
    let by_sku = |db: &Database, sku: &str| db.list_products(false).unwrap().into_iter().find(|p| p.sku == sku).unwrap().tax_rate_bp;
    assert_eq!(by_sku(&db, "A"), Some(900));
    assert_eq!(by_sku(&db, "B"), Some(1900));
    assert_eq!(by_sku(&db, "C"), Some(0));
    assert_eq!(by_sku(&db, "D"), Some(950));
    assert_eq!(by_sku(&db, "E"), None);
    // Blank cell: unchanged. Word `default`: clears.
    let r = db.import_products("sku;name;price;tva\nA;Pain;50;\n".as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!((r.updated, r.unchanged), (0, 1));
    assert_eq!(by_sku(&db, "A"), Some(900));
    let r = db.import_products("sku;name;price;tva\nA;Pain;50;default\n".as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!(r.updated, 1);
    assert_eq!(by_sku(&db, "A"), None);
    // Export writes numbers and `default`, and re-importing it changes nothing.
    let out = db.export_products_csv(CsvFormat::STANDARD).unwrap();
    let t = String::from_utf8_lossy(&out).to_string();
    assert!(t.lines().next().unwrap().ends_with(",tva"), "{t}");
    assert!(t.lines().any(|l| l.starts_with("D,") && l.ends_with(",9.5")), "{t}");
    assert!(t.lines().any(|l| l.starts_with("A,") && l.ends_with(",default")), "{t}");
    let r = db.import_products(&out, ImportOptions::default()).unwrap();
    assert_eq!((r.added, r.updated, r.errors), (0, 0, 0));
}

#[test]
fn bad_tva_cells_are_row_errors() {
    let mut db = Database::open_in_memory().unwrap();
    let r = db.import_products("sku;name;price;tva\nA;A;1;abc\nB;B;1;101\nC;C;1;-5\nD;D;1;19\n".as_bytes(), ImportOptions::default()).unwrap();
    assert_eq!((r.added, r.errors), (1, 3));
}
