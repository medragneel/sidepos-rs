use crate::{Error, Result};
use rusqlite::Connection;
use std::path::Path;

/// Ordered migrations. Index + 1 == schema version stored in `PRAGMA user_version`.
/// Never edit an existing entry; append a new one.
pub(crate) const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_init.sql"),
    include_str!("../migrations/002_shifts_refunds.sql"),
    include_str!("../migrations/003_settings.sql"),
    include_str!("../migrations/004_users.sql"),
    include_str!("../migrations/005_recovery.sql"),
    include_str!("../migrations/006_currency.sql"),
    include_str!("../migrations/007_partial_refunds.sql"),
    include_str!("../migrations/008_audit_append_only.sql"),
    include_str!("../migrations/009_categories.sql"),
    include_str!("../migrations/010_tax.sql"),
    include_str!("../migrations/011_customers_credit.sql"),
];

pub struct Database {
    pub(crate) conn: Connection,
    /// Logged-in user for permission checks. `None` = no login (system / tests): everything allowed.
    pub(crate) actor: Option<(i64, crate::users::Role)>,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let mut db = Database { conn, actor: None };
        db.migrate()?;
        // A crash may have left a stale login marker behind.
        db.conn.execute("UPDATE session_actor SET user_id = NULL", [])?;
        Ok(db)
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    pub(crate) fn migrate(&mut self) -> Result<()> {
        let current = self.schema_version()? as usize;
        if current > MIGRATIONS.len() {
            return Err(Error::Invalid(format!(
                "database schema v{current} is newer than this app (v{})",
                MIGRATIONS.len()
            )));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Runs SQLite's integrity and foreign-key checks.
    pub fn verify_integrity(&self) -> Result<()> {
        let res: String = self.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if res != "ok" {
            return Err(Error::Integrity(res));
        }
        let fk_violations: i64 =
            self.conn.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
        if fk_violations > 0 {
            return Err(Error::Integrity(format!("{fk_violations} foreign key violations")));
        }
        Ok(())
    }

    /// Consistent online backup to a new file (safe while the app is running).
    pub fn backup_to(&self, dest: impl AsRef<Path>) -> Result<()> {
        let dest = dest.as_ref().to_string_lossy().replace('\'', "''");
        self.conn.execute_batch(&format!("VACUUM INTO '{dest}'"))?;
        Ok(())
    }
}

impl Database {
    /// Writes `sidepos-YYYYMMDD-HHMMSS.db` (local time) into `dir` and returns its path.
    /// The backup is consistent even while the app is running, and is integrity-checked before returning.
    pub fn backup_auto(&self, dir: impl AsRef<Path>) -> Result<std::path::PathBuf> {
        self.require(crate::users::Permission::ManageSettings, "creating backups")?;
        self.backup_with_prefix(dir, "sidepos")
    }

    pub(crate) fn backup_with_prefix(&self, dir: impl AsRef<Path>, prefix: &str) -> Result<std::path::PathBuf> {
        std::fs::create_dir_all(dir.as_ref())?;
        let stamp: String =
            self.conn.query_row("SELECT strftime('%Y%m%d-%H%M%S','now','localtime')", [], |r| r.get(0))?;
        let path = dir.as_ref().join(format!("{prefix}-{stamp}.db"));
        if path.exists() {
            return Err(Error::Invalid("a backup was already made this second".into()));
        }
        self.backup_to(&path)?;
        // Verify the copy itself, not just the source.
        Database::open(&path)?.verify_integrity()?;
        Ok(path)
    }
}
