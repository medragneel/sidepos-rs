use sidepos_core::db::Database;

fn backups(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let d = dir.join("pre-upgrade-backups");
    let mut v: Vec<_> = std::fs::read_dir(d).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn user_version(p: &std::path::Path) -> i64 {
    rusqlite::Connection::open(p).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
}

#[test]
fn upgrading_keeps_a_copy_of_the_old_database_and_all_data() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("pos.db");
    {
        let _old = Database::open_limited(&p, 5).unwrap();
    }
    // data written by the "old" app version
    rusqlite::Connection::open(&p)
        .unwrap()
        .execute("INSERT INTO settings (key, value) VALUES ('shop_name', 'Épicerie Nour') ON CONFLICT(key) DO UPDATE SET value = excluded.value", [])
        .unwrap();
    assert!(backups(dir.path()).is_empty(), "a fresh database needs no upgrade backup");

    let db = Database::open(&p).unwrap();
    let latest = db.schema_version().unwrap();
    assert!(latest > 5);
    assert_eq!(db.get_setting("shop_name").unwrap(), "Épicerie Nour", "data survives the upgrade");
    drop(db);

    let b = backups(dir.path());
    assert_eq!(b.len(), 1);
    let name = b[0].file_name().unwrap().to_string_lossy().to_string();
    assert!(name.contains("-v5-to-v") && name.ends_with(".db"), "{name}");
    assert_eq!(user_version(&b[0]), 5, "the backup is the old version, untouched");
    let c = rusqlite::Connection::open(&b[0]).unwrap();
    let shop: String = c.query_row("SELECT value FROM settings WHERE key = 'shop_name'", [], |r| r.get(0)).unwrap();
    assert_eq!(shop, "Épicerie Nour");

    // starting again changes nothing, so it must not make another copy
    Database::open(&p).unwrap();
    assert_eq!(backups(dir.path()).len(), 1);
}

#[test]
fn a_brand_new_database_makes_no_backup() {
    let dir = tempfile::tempdir().unwrap();
    Database::open(dir.path().join("pos.db")).unwrap();
    assert!(backups(dir.path()).is_empty());
}

#[test]
fn only_the_newest_few_upgrade_backups_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("pos.db");
    for step in 1..=8 {
        // each round: an old-version file, then the upgrade
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(dir.path().join("pos.db-wal"));
        let _ = std::fs::remove_file(dir.path().join("pos.db-shm"));
        drop(Database::open_limited(&p, 3).unwrap());
        drop(Database::open(&p).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(1100)); // stamps have 1 s resolution
        let _ = step;
    }
    assert_eq!(backups(dir.path()).len(), 5);
}

#[test]
fn a_database_from_a_newer_app_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("pos.db");
    drop(Database::open(&p).unwrap());
    rusqlite::Connection::open(&p).unwrap().execute_batch("PRAGMA user_version = 999").unwrap();
    assert!(Database::open(&p).is_err());
    assert_eq!(user_version(&p), 999);
}
