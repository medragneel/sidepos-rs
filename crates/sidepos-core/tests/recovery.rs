use sidepos_core::users::Role;
use sidepos_core::{Database, Error};

fn owner_db() -> (Database, String) {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    let code = db.new_recovery_code("1234").unwrap();
    db.logout().unwrap();
    (db, code)
}

#[test]
fn code_has_expected_shape_and_differs_each_time() {
    let (mut db, c1) = owner_db();
    assert_eq!(c1.len(), 23);
    assert!(c1.split('-').count() == 4 && c1.split('-').all(|g| g.len() == 5 && g.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())), "{c1}");
    db.login("Owner", "1234").unwrap();
    let c2 = db.new_recovery_code("1234").unwrap();
    assert_ne!(c1, c2);
}

#[test]
fn recovery_resets_pin_and_rotates_the_code() {
    let (mut db, code) = owner_db();
    let new_code = db.reset_pin_with_recovery("Owner", &code, "9876").unwrap();
    assert_ne!(code, new_code);
    assert!(db.login("Owner", "1234").is_err(), "old PIN must stop working");
    assert!(db.login("Owner", "9876").is_ok());
    db.logout().unwrap();
    // The used code is dead; the new one works.
    assert!(matches!(db.reset_pin_with_recovery("Owner", &code, "1111"), Err(Error::BadRecovery)));
    assert!(db.reset_pin_with_recovery("Owner", &new_code, "1111").is_ok());
}

#[test]
fn code_is_accepted_in_any_case_and_without_dashes() {
    let (mut db, code) = owner_db();
    let sloppy = code.replace('-', " ").to_lowercase();
    db.reset_pin_with_recovery("owner", &sloppy, "4321").unwrap();
    assert!(db.login("Owner", "4321").is_ok());
}

#[test]
fn locked_out_owner_can_still_recover() {
    let (mut db, code) = owner_db();
    for _ in 0..5 {
        let _ = db.login("Owner", "0000");
    }
    assert!(matches!(db.login("Owner", "1234"), Err(Error::Locked)));
    db.reset_pin_with_recovery("Owner", &code, "5555").unwrap();
    assert!(db.login("Owner", "5555").is_ok(), "lockout must be cleared by recovery");
}

#[test]
fn wrong_codes_are_rate_limited_even_for_the_right_code() {
    let (mut db, code) = owner_db();
    for _ in 0..5 {
        assert!(matches!(db.reset_pin_with_recovery("Owner", "AAAAA-AAAAA-AAAAA-AAAAA", "5555"), Err(Error::BadRecovery)));
    }
    let err = db.reset_pin_with_recovery("Owner", &code, "5555").unwrap_err();
    assert!(err.to_string().contains("too many"), "{err}");
    assert!(db.login("Owner", "1234").is_ok(), "PIN must be unchanged");
}

#[test]
fn invalid_new_pin_does_not_consume_the_code() {
    let (mut db, code) = owner_db();
    assert!(db.reset_pin_with_recovery("Owner", &code, "12").is_err());
    assert!(db.reset_pin_with_recovery("Owner", &code, "abcd").is_err());
    assert!(db.reset_pin_with_recovery("Owner", &code, "7777").is_ok(), "code must still be valid");
}

#[test]
fn unknown_user_non_owner_and_no_code_all_get_the_same_generic_error() {
    let (mut db, code) = owner_db();
    db.login("Owner", "1234").unwrap();
    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    db.create_user("Owner2", "3333", Role::Owner).unwrap(); // owner who never generated a code
    db.logout().unwrap();
    for name in ["Nobody", "Mgr", "Owner2"] {
        let e = db.reset_pin_with_recovery(name, &code, "5555").unwrap_err();
        assert!(matches!(e, Error::BadRecovery), "{name}: {e}");
    }
    // A code is bound to its owner: Owner's code does not unlock Owner2 even once Owner2 has a code.
    db.login("Owner2", "3333").unwrap();
    db.new_recovery_code("3333").unwrap();
    db.logout().unwrap();
    assert!(matches!(db.reset_pin_with_recovery("Owner2", &code, "5555"), Err(Error::BadRecovery)));
}

#[test]
fn creating_a_code_needs_a_logged_in_owner_and_the_correct_pin() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    assert!(matches!(db.new_recovery_code("1234"), Err(Error::Forbidden(_))), "not logged in");
    db.login("Owner", "1234").unwrap();
    assert!(matches!(db.new_recovery_code("9999"), Err(Error::BadCredentials)));
    db.create_user("Mgr", "2222", Role::Manager).unwrap();
    db.logout().unwrap();
    db.login("Mgr", "2222").unwrap();
    assert!(matches!(db.new_recovery_code("2222"), Err(Error::Forbidden(_))), "managers cannot");
}

#[test]
fn guessing_the_pin_through_the_code_screen_also_locks_the_account() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    db.login("Owner", "1234").unwrap();
    for _ in 0..5 {
        let _ = db.new_recovery_code("0000");
    }
    assert!(matches!(db.new_recovery_code("1234"), Err(Error::Locked)));
}

#[test]
fn code_is_never_stored_in_clear_and_audit_records_reset() {
    let (mut db, code) = owner_db();
    db.reset_pin_with_recovery("Owner", &code, "5555").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("b.db");
    db.backup_to(&p).unwrap();
    let c = rusqlite::Connection::open(&p).unwrap();
    let h: String = c.query_row("SELECT recovery_hash FROM users", [], |r| r.get(0)).unwrap();
    assert!(h.starts_with("$argon2"));
    let raw = std::fs::read(&p).unwrap();
    let hex_plain = code.replace('-', "");
    assert!(!raw.windows(hex_plain.len()).any(|w| w == hex_plain.as_bytes()), "code leaked into the file");
    let n: i64 = c.query_row("SELECT count(*) FROM audit_log WHERE action='pin_reset_with_recovery'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn has_recovery_code_reflects_state() {
    let mut db = Database::open_in_memory().unwrap();
    db.create_user("Owner", "1234", Role::Owner).unwrap();
    let id = db.login("Owner", "1234").unwrap().id;
    assert!(!db.has_recovery_code(id).unwrap());
    db.new_recovery_code("1234").unwrap();
    assert!(db.has_recovery_code(id).unwrap());
}
