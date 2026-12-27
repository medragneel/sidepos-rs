use sidepos_core::csvio::{parse_amount, CsvFormat, ImportOptions, RowAction};
use sidepos_core::model::*;
use sidepos_core::reports::Grain;
use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn np(sku: &str, name: &str, price: i64, cost: i64, stock: i64) -> NewProduct {
    NewProduct { sku: sku.into(), barcode: None, name: name.into(), price, cost, stock, low_stock_threshold: 2 }
}
fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}
fn opts() -> ImportOptions {
    ImportOptions::default()
}

// ---------- number parsing

#[test]
fn amounts_parse_in_every_common_style() {
    for (input, want) in [
        ("1250", 125_000), ("1250.50", 125_050), ("1250,5", 125_050), ("1 250,50", 125_050),
        ("1.250,50", 125_050), ("1,250.50", 125_050), ("1.250.000", 125_000_000), ("1 500 DA", 150_000),
        ("1500dzd", 150_000), ("0,5", 50), ("12.", 1_200), ("12\u{a0}000", 1_200_000),
    ] {
        assert_eq!(parse_amount(input), Ok(want), "{input:?}");
    }
}

#[test]
fn ambiguous_negative_and_garbage_amounts_are_rejected() {
    for bad in ["1,250", "1.250", "-5", "abc", "12.3456", "", "1,2,3", "1.25.5", "1,250,50", "12 EUR", "1.2,3.4"] {
        assert!(parse_amount(bad).is_err(), "{bad:?} must be rejected");
    }
    assert!(parse_amount("1,250").unwrap_err().contains("ambiguous"));
}

// ---------- export

#[test]
fn products_export_round_trips_through_import() {
    let mut db = Database::open_in_memory().unwrap();
    let mut weird = np("W1", "Café, \"crème\"", 12050, 9000, 7);
    weird.barcode = Some("6131234567890".into());
    db.add_product(weird).unwrap();
    db.add_product(np("W2", "Line one\nLine two", 100, 40, 0)).unwrap();
    db.add_product(np("W3", "منتج عربي", 99_900, 0, 3)).unwrap();

    for fmt in [CsvFormat::STANDARD, CsvFormat::EXCEL_FR] {
        let bytes = db.export_products_csv(fmt).unwrap();
        let mut fresh = Database::open_in_memory().unwrap();
        let rep = fresh.import_products(&bytes, opts()).unwrap();
        assert_eq!((rep.added, rep.errors), (3, 0), "{fmt:?}: {:?}", rep.rows);
        for want in db.search_products("").unwrap() {
            let got = fresh.find_by_barcode(&want.sku).unwrap().unwrap();
            assert_eq!(
                (got.name.as_str(), got.price, got.cost, got.stock, got.low_stock_threshold, got.barcode.as_deref()),
                (want.name.as_str(), want.price, want.cost, want.stock, want.low_stock_threshold, want.barcode.as_deref()),
                "{fmt:?} {}", want.sku
            );
        }
    }
}

#[test]
fn excel_fr_format_has_bom_semicolons_and_decimal_commas() {
    let mut db = Database::open_in_memory().unwrap();
    db.add_product(np("A", "Alpha", 12050, 9000, 1)).unwrap();
    let b = db.export_products_csv(CsvFormat::EXCEL_FR).unwrap();
    assert_eq!(&b[..3], &[0xEF, 0xBB, 0xBF], "UTF-8 BOM");
    let t = text(&b[3..]);
    assert!(t.starts_with("sku;barcode;name;price;cost;stock;low_stock_threshold;active;category;brand;weight;tva\r\n"), "{t}");
    assert!(t.contains("A;;Alpha;120,50;90,00;1;2;yes;"), "{t}");
    let s = text(&db.export_products_csv(CsvFormat::STANDARD).unwrap()[3..]);
    assert!(s.contains("A,,Alpha,120.50,90.00,1,2,yes,"), "{s}");
}

#[test]
fn spreadsheet_formulas_in_text_cells_are_neutralised() {
    let mut db = Database::open_in_memory().unwrap();
    db.add_product(np("F1", "=HYPERLINK(\"http://evil\")", 100, 0, 0)).unwrap();
    db.add_product(np("F2", "-2+3", 100, 0, 0)).unwrap();
    db.add_product(np("F3", "@SUM(A1)", 100, 0, 0)).unwrap();
    db.add_product(np("F4", "+cmd", 100, 0, 0)).unwrap();
    let t = text(&db.export_products_csv(CsvFormat::STANDARD).unwrap()[3..]);
    for name in ["'=HYPERLINK", "'-2+3", "'@SUM", "'+cmd"] {
        assert!(t.contains(name), "{name} not neutralised in:\n{t}");
    }
    assert!(t.contains(",1.00,"), "numbers must not be touched");
}

fn db_with_sales() -> Database {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    let a = db.add_product(np("A", "Alpha", 1000, 400, 20)).unwrap();
    let go = |db: &mut Database, k: &str, qty: i64, pay: i64| {
        db.checkout(CheckoutRequest {
            idempotency_key: k.into(),
            lines: vec![CartLine { product_id: a, qty, discount: 0 }],
            payments: vec![PaymentInput { method: PaymentMethod::Cash, amount: pay }],
        })
        .unwrap()
    };
    go(&mut db, "1", 2, 2000);
    let r = go(&mut db, "2", 1, 1500);
    db.refund_sale(r.sale_id, "").unwrap();
    db
}

#[test]
fn sales_export_lists_sales_with_status_cashier_and_refunds() {
    let db = db_with_sales();
    let t = text(&db.export_sales_csv("2000-01-01", "2999-12-31", CsvFormat::STANDARD).unwrap()[3..]);
    let lines: Vec<&str> = t.trim_end().split("\r\n").collect();
    assert_eq!(lines[0], "date,time,receipt,status,cashier,total,cash,card,credit,profit,refunded");
    assert_eq!(lines.len(), 3, "{t}");
    assert!(lines[1].contains(",R00000001,completed,Owner,20.00,20.00,0.00,0.00,12.00,0.00"), "{}", lines[1]);
    assert!(lines[2].contains(",R00000002,refunded,Owner,10.00,10.00,0.00,0.00,6.00,10.00"), "{}", lines[2]);
    // Out-of-range dates give just the header.
    let empty = text(&db.export_sales_csv("2000-01-01", "2000-01-02", CsvFormat::STANDARD).unwrap()[3..]);
    assert_eq!(empty.trim_end().split("\r\n").count(), 1);
}

#[test]
fn sale_lines_and_summary_exports() {
    let db = db_with_sales();
    let t = text(&db.export_sale_lines_csv("2000-01-01", "2999-12-31", CsvFormat::EXCEL_FR).unwrap()[3..]);
    let lines: Vec<&str> = t.trim_end().split("\r\n").collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[1].ends_with(";Alpha;2;10,00;0,00;20,00;4,00;12,00"), "{}", lines[1]);
    let s = text(&db.export_summary_csv(Grain::Day, CsvFormat::STANDARD).unwrap()[3..]);
    let sl: Vec<&str> = s.trim_end().split("\r\n").collect();
    assert_eq!(sl[0], "period,sales,revenue,profit,cash,card,credit,refunded");
    assert_eq!(sl.len(), 2);
    assert!(sl[1].ends_with(",1,20.00,12.00,20.00,0.00,0.00,10.00"), "{}", sl[1]);
}

#[test]
fn invalid_dates_are_rejected() {
    let db = db_with_sales();
    for bad in ["2026-13-45", "abc", "", "2026-1-1"] {
        assert!(matches!(db.export_sales_csv(bad, "2999-12-31", CsvFormat::STANDARD), Err(Error::Invalid(_))), "{bad:?}");
    }
}

// ---------- import

#[test]
fn french_excel_file_with_accents_headers_and_decimal_commas_imports() {
    let csv = "\u{feff}Référence;Désignation;Prix de vente;Prix d'achat;Quantité;Code-barres;Seuil\r\n\
               A1;Café moulu;1 250,50;900;12;6131234567890;3\r\n\
               A2;Thé;300;;5;;\r\n";
    let mut db = Database::open_in_memory().unwrap();
    let rep = db.import_products(csv.as_bytes(), opts()).unwrap();
    assert_eq!((rep.added, rep.errors), (2, 0), "{:?}", rep.rows);
    let a1 = db.find_by_barcode("6131234567890").unwrap().unwrap();
    assert_eq!((a1.sku.as_str(), a1.name.as_str(), a1.price, a1.cost, a1.stock, a1.low_stock_threshold), ("A1", "Café moulu", 125_050, 90_000, 12, 3));
    let a2 = db.find_by_barcode("A2").unwrap().unwrap();
    assert_eq!((a2.price, a2.cost, a2.stock), (30_000, 0, 5));
}

#[test]
fn windows_1252_files_from_older_excel_are_decoded() {
    let mut bytes = b"sku,name,price\r\nA1,Caf".to_vec();
    bytes.push(0xE9); // 'é' in Windows-1252, invalid as UTF-8
    bytes.extend_from_slice(b",10\r\n");
    let mut db = Database::open_in_memory().unwrap();
    let rep = db.import_products(&bytes, opts()).unwrap();
    assert!(rep.assumed_windows_1252);
    assert_eq!(db.find_by_barcode("A1").unwrap().unwrap().name, "Café");
}

#[test]
fn tab_separated_and_blank_lines_and_extra_columns() {
    let csv = "sku\tname\tprice\tNotes\r\nA\tAlpha\t5\tfrom supplier\r\n\r\n\t\t\t\r\nB\tBeta\t6\t\r\n";
    let mut db = Database::open_in_memory().unwrap();
    let rep = db.import_products(csv.as_bytes(), opts()).unwrap();
    assert_eq!((rep.added, rep.errors), (2, 0));
    assert_eq!(rep.ignored_columns, vec!["Notes".to_string()]);
}

#[test]
fn preview_changes_nothing_and_matches_the_real_import() {
    let csv = "sku,name,price,stock\nA,Alpha,10,5\nB,Beta,20,6\n";
    let mut db = Database::open_in_memory().unwrap();
    let prev = db.preview_product_import(csv.as_bytes(), opts()).unwrap();
    assert_eq!((prev.added, prev.updated), (2, 0));
    assert!(db.search_products("").unwrap().is_empty(), "preview must not write");
    let real = db.import_products(csv.as_bytes(), opts()).unwrap();
    assert_eq!(prev.rows, real.rows);
    assert_eq!(db.search_products("").unwrap().len(), 2);
    db.verify_integrity().unwrap();
}

#[test]
fn bad_rows_are_reported_and_skipped_while_good_rows_import() {
    let mut db = Database::open_in_memory().unwrap();
    let mut taken = np("OLD", "Existing", 100, 0, 0);
    taken.barcode = Some("111".into());
    db.add_product(taken).unwrap();
    let csv = "sku,name,price,barcode\n\
               G1,Good,10,\n\
               B1,Ambiguous price,\"1,250\",\n\
               B2,,10,\n\
               G1,Duplicate sku,10,\n\
               B3,Barcode taken,10,111\n\
               G2,Good two,10,222\n\
               B4,Same barcode in file,10,222\n\
               ,No sku,10,\n";
    let rep = db.import_products(csv.as_bytes(), opts()).unwrap();
    assert_eq!((rep.added, rep.errors), (2, 6), "{:#?}", rep.rows);
    let err = |sku: &str| match &rep.rows.iter().find(|r| r.sku == sku && matches!(r.action, RowAction::Error(_))).unwrap().action {
        RowAction::Error(m) => m.clone(),
        _ => unreachable!(),
    };
    assert!(err("B1").contains("ambiguous"));
    assert!(err("B2").contains("name"));
    assert!(err("B3").contains("belongs to SKU OLD"));
    assert!(err("B4").contains("belongs to SKU G2"));
    assert!(rep.rows.iter().any(|r| matches!(&r.action, RowAction::Error(m) if m.contains("duplicate SKU"))));
    assert_eq!(db.search_products("").unwrap().len(), 3, "OLD + G1 + G2 only");
}

#[test]
fn existing_products_update_but_keep_live_stock_unless_asked() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.add_product(np("A", "Old name", 100, 40, 10)).unwrap();
    let csv = "sku,name,price,stock\nA,New name,200,99\n";

    let rep = db.import_products(csv.as_bytes(), opts()).unwrap();
    assert_eq!((rep.added, rep.updated), (0, 1));
    assert!(rep.rows[0].warnings[0].contains("ignored"));
    let p = db.get_product(id).unwrap();
    assert_eq!((p.name.as_str(), p.price, p.cost, p.stock), ("New name", 20_000, 40, 10), "price 200 = 200.00 = 20000 minor units; cost column absent => untouched");

    // Re-importing the same data changes nothing.
    let again = db.import_products(csv.as_bytes(), opts()).unwrap();
    assert_eq!((again.updated, again.unchanged), (0, 1));

    // Opt in to stock changes: recorded as an adjustment so the ledger still explains stock.
    let with_stock = db.import_products(csv.as_bytes(), ImportOptions { update_existing_stock: true }).unwrap();
    assert_eq!(with_stock.updated, 1);
    assert_eq!(db.get_product(id).unwrap().stock, 99);
    assert_eq!(db.movement_sum(id).unwrap(), 99);
}

#[test]
fn missing_required_columns_give_a_helpful_error() {
    let mut db = Database::open_in_memory().unwrap();
    let e = db.import_products(b"name,qty\nAlpha,3\n", opts()).unwrap_err().to_string();
    assert!(e.contains("sku") && e.contains("price") && e.contains("Columns found: name, qty"), "{e}");
}

#[test]
fn cashier_cannot_import_or_export_but_manager_can() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    db.create_user("Cash", "1111", Role::Cashier).unwrap();
    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    db.logout().unwrap();

    db.login("Cash", "1111").unwrap();
    let f = |r: Result<_, Error>| matches!(r, Err(Error::Forbidden(_)));
    assert!(f(db.import_products(b"sku,name,price\nA,A,1\n", opts()).map(|_| ())));
    assert!(f(db.preview_product_import(b"sku,name,price\nA,A,1\n", opts()).map(|_| ())));
    assert!(f(db.export_products_csv(CsvFormat::STANDARD).map(|_| ())));
    assert!(f(db.export_sales_csv("2000-01-01", "2999-12-31", CsvFormat::STANDARD).map(|_| ())));
    assert!(f(db.export_summary_csv(Grain::Day, CsvFormat::STANDARD).map(|_| ())));
    db.logout().unwrap();

    db.login("Mgr", "2222").unwrap();
    assert_eq!(db.import_products(b"sku,name,price\nA,A,1\n", opts()).unwrap().added, 1);
    assert!(db.export_products_csv(CsvFormat::STANDARD).is_ok());
    assert!(db.export_sales_csv("2000-01-01", "2999-12-31", CsvFormat::STANDARD).is_ok());
}

#[test]
fn oversized_files_are_refused() {
    let mut db = Database::open_in_memory().unwrap();
    let big = vec![b'a'; 21 * 1024 * 1024];
    assert!(db.import_products(&big, opts()).is_err());
}

#[test]
fn local_date_helpers_have_the_expected_shape() {
    let db = Database::open_in_memory().unwrap();
    let (today, start, stamp) = (db.local_today().unwrap(), db.local_month_start().unwrap(), db.local_stamp().unwrap());
    assert_eq!((today.len(), start.len(), stamp.len()), (10, 10, 15));
    assert!(start.ends_with("-01") && start <= today && start[..7] == today[..7]);
    assert_eq!(stamp[..8], today.replace('-', ""));
}

#[test]
fn the_sample_import_file_offered_in_the_app_imports_cleanly() {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(sidepos_core::csvio::PRODUCT_IMPORT_TEMPLATE.as_bytes());
    let mut db = Database::open_in_memory().unwrap();
    let rep = db.import_products(&bytes, opts()).unwrap();
    assert_eq!((rep.added, rep.errors), (2, 0), "{:?}", rep.rows);
    let cafe = db.find_by_barcode("6130000000011").unwrap().unwrap();
    assert_eq!((cafe.name.as_str(), cafe.price, cafe.cost, cafe.stock), ("Café moulu 250g", 45_000, 30_000, 24));
}
