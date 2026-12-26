use sidepos_core::i18n::{all, tf, tr};
use sidepos_core::receipt::Lang;
use std::collections::HashSet;

fn placeholders(s: &str) -> Vec<String> {
    let mut v: Vec<String> = (0..9).map(|i| format!("{{{i}}}")).filter(|p| s.contains(p.as_str())).collect();
    v.sort();
    v
}

#[test]
fn table_is_complete_and_consistent() {
    let mut seen = HashSet::new();
    for (en, fr, ar) in all() {
        assert!(seen.insert(*en), "duplicate key: {en}");
        assert!(!fr.trim().is_empty() && !ar.trim().is_empty(), "empty translation for {en:?}");
        assert_eq!(placeholders(en), placeholders(fr), "French placeholders differ: {en}");
        assert_eq!(placeholders(en), placeholders(ar), "Arabic placeholders differ: {en}");
        assert!(ar.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)) || ar.chars().all(|c| !c.is_alphabetic() || c.is_ascii()),
            "Arabic text for {en:?} has no Arabic letters: {ar}");
    }
}

/// Every text the app asks to translate must be in the table, otherwise French and Arabic
/// users would silently see English.
#[test]
fn every_text_used_by_the_app_is_translated() {
    let src = include_str!("../../sidepos-app/src/main.rs");
    let keys: HashSet<&str> = all().iter().map(|e| e.0).collect();
    let mut missing = vec![];
    let mut checked = 0;
    for call in ["tr(\"", "tf(\""] {
        let mut rest = src;
        while let Some(pos) = rest.find(call) {
            // skip calls that are really part of a longer identifier such as `str(` or `attr(`
            let before = rest[..pos].chars().last();
            rest = &rest[pos + call.len()..];
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let mut end = 0;
            let b = rest.as_bytes();
            while end < b.len() && !(b[end] == b'"' && b[end - 1.min(end)] != b'\\') {
                end += 1;
            }
            let key = rest[..end].replace("\\\"", "\"").replace("\\'", "'");
            checked += 1;
            if !keys.contains(key.as_str()) {
                missing.push(key);
            }
        }
    }
    assert!(checked > 200, "only found {checked} calls, the scan is broken");
    assert!(missing.is_empty(), "not translated: {missing:#?}");
}

#[test]
fn english_is_the_identity_and_unknown_text_falls_back() {
    assert_eq!(tr(Lang::En, "Checkout"), "Checkout");
    assert_eq!(tr(Lang::Fr, "Checkout"), "Caisse");
    assert_eq!(tr(Lang::Ar, "Checkout"), "الصندوق");
    assert_eq!(tr(Lang::Fr, "text nobody translated"), "text nobody translated");
}

#[test]
fn placeholders_can_be_reordered_by_a_translation() {
    let a = vec!["R-1".to_string(), "50.00".to_string()];
    assert_eq!(tf(Lang::En, "{0} paid. Change: {1}", &a), "R-1 paid. Change: 50.00");
    assert_eq!(tf(Lang::Fr, "{0} paid. Change: {1}", &a), "R-1 payé. Monnaie : 50.00");
    assert!(tf(Lang::Ar, "{0} paid. Change: {1}", &a).contains("R-1"));
}

#[test]
fn already_formatted_error_messages_are_translated_with_their_values() {
    use sidepos_core::Error;
    let e = Error::InsufficientStock { name: "Lait".into(), available: 2, requested: 5 }.to_string();
    assert_eq!(tr(Lang::Fr, &e), "stock insuffisant pour « Lait » : 2 disponible(s), 5 demandé(s)");
    let e = Error::Invalid("SKU 'A1' is already used by 'Pain'".into()).to_string();
    assert_eq!(tr(Lang::Fr, &e), "saisie invalide : le SKU « A1 » est déjà utilisé par « Pain »");
    // a reason nested inside "permission denied: ..."
    let e = Error::Forbidden("refunding sales").to_string();
    assert_eq!(tr(Lang::Fr, &e), "permission refusée : rembourser des ventes");
    assert!(tr(Lang::Ar, &Error::BadCredentials.to_string()).contains("الرقم السري"));
    let e = Error::NotFound("product 7".into()).to_string();
    assert_eq!(tr(Lang::Fr, &e), "introuvable : produit 7");
    // unknown messages stay readable
    assert_eq!(tr(Lang::Fr, "disk on fire"), "disk on fire");
}

#[test]
fn every_error_the_core_can_raise_has_a_translation() {
    // scan the core sources for fixed error messages and make sure each one is in the table
    let keys: HashSet<&str> = all().iter().map(|e| e.0).collect();
    let mut missing = vec![];
    for (name, src) in [
        ("sales", include_str!("../src/sales.rs")), ("shifts", include_str!("../src/shifts.rs")),
        ("users", include_str!("../src/users.rs")), ("products", include_str!("../src/products.rs")),
        ("refunds", include_str!("../src/refunds.rs")), ("categories", include_str!("../src/categories.rs")),
        ("tax", include_str!("../src/tax.rs")), ("restore", include_str!("../src/restore.rs")),
        ("recovery", include_str!("../src/recovery.rs")), ("pay", include_str!("../src/pay.rs")),
        ("reports", include_str!("../src/reports.rs")), ("csvio", include_str!("../src/csvio.rs")),
        ("audit", include_str!("../src/audit.rs")), ("customers", include_str!("../src/customers.rs")),
        ("labels", include_str!("../src/labels.rs")), ("printing", include_str!("../src/printing.rs")),
        ("purchasing", include_str!("../src/purchasing.rs")),
        ("stocktake", include_str!("../src/stocktake.rs")),
    ] {
        for marker in ["Error::Invalid(\"", "Error::Forbidden(\""] {
            let mut rest = src;
            while let Some(p) = rest.find(marker) {
                rest = &rest[p + marker.len()..];
                let end = rest.find('"').unwrap();
                let msg = &rest[..end];
                if !keys.contains(msg) {
                    missing.push(format!("{name}: {msg}"));
                }
            }
        }
    }
    assert!(missing.is_empty(), "untranslated core errors: {missing:#?}");
}

#[test]
fn ui_language_is_saved_without_login_and_receipts_follow_it_until_chosen() {
    use sidepos_core::Database;
    let mut db = Database::open_in_memory().unwrap();
    assert_eq!(db.ui_lang(), Lang::En);
    db.set_ui_lang(Lang::Ar).unwrap();
    assert_eq!(db.ui_lang(), Lang::Ar);
    assert_eq!(db.print_settings().unwrap().lang, Lang::Ar, "receipt follows the interface language by default");
    db.set_print_settings("", 58, Lang::Fr).unwrap();
    db.set_ui_lang(Lang::En).unwrap();
    assert_eq!(db.print_settings().unwrap().lang, Lang::Fr, "an explicit receipt language wins");
}
