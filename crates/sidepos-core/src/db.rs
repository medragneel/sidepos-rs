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
    include_str!("../migrations/012_suppliers_purchasing.sql"),
    include_str!("../migrations/013_stock_counts.sql"),
    include_str!("../migrations/014_brand_weight.sql"),
];

pub struct Database {
    pub(crate) conn: Connection,
    /// Logged-in user for permission checks. `None` = no login (system / tests): everything allowed.
    pub(crate) actor: Option<(i64, crate::users::Role)>,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_to(path, MIGRATIONS.len())
    }

    /// Opens (and migrates) only up to `max_version`. Used by tests to build an "older" database.
    #[doc(hidden)]
    pub fn open_limited(path: impl AsRef<Path>, max_version: usize) -> Result<Self> {
        Self::open_to(path, max_version)
    }

    fn open_to(path: impl AsRef<Path>, limit: usize) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let backup_dir = path.parent().map(|p| p.join("pre-upgrade-backups"));
        Self::init(Connection::open(path)?, limit, backup_dir.as_deref())
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, MIGRATIONS.len(), None)
    }

    fn init(conn: Connection, limit: usize, backup_dir: Option<&Path>) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let mut db = Database { conn, actor: None };
        // Installing a new version of the app must never put the shop's data at risk: if this
        // start will change an existing database, keep a copy of it first.
        if let Some(dir) = backup_dir {
            let current = db.schema_version()? as usize;
            if current > 0 && current < limit {
                db.backup_before_upgrade(dir, current, limit)?;
            }
        }
        db.migrate_to(limit)?;
        // A crash may have left a stale login marker behind.
        if limit == MIGRATIONS.len() {
            db.conn.execute("UPDATE session_actor SET user_id = NULL", [])?;
        }
        Ok(db)
    }

    fn backup_before_upgrade(&self, dir: &Path, from: usize, to: usize) -> Result<()> {
        const KEEP: usize = 5;
        let fail = |e: String| Error::Invalid(format!("could not back up the data before upgrading: {e}"));
        std::fs::create_dir_all(dir).map_err(|e| fail(e.to_string()))?;
        let stamp: String = self.conn.query_row("SELECT strftime('%Y%m%d-%H%M%S', 'now', 'localtime')", [], |r| r.get(0))?;
        self.backup_to(dir.join(format!("pre-upgrade-{stamp}-v{from}-to-v{to}.db"))).map_err(|e| fail(e.to_string()))?;
        // keep the newest few only
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| fail(e.to_string()))?
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("pre-upgrade-"))
            .map(|e| e.path())
            .collect();
        files.sort();
        for old in files.iter().take(files.len().saturating_sub(KEEP)) {
            let _ = std::fs::remove_file(old);
        }
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    pub(crate) fn migrate(&mut self) -> Result<()> {
        self.migrate_to(MIGRATIONS.len())
    }

    fn migrate_to(&mut self, limit: usize) -> Result<()> {
        let current = self.schema_version()? as usize;
        if current > MIGRATIONS.len() {
            return Err(Error::Invalid(format!(
                "database schema v{current} is newer than this app (v{})",
                MIGRATIONS.len()
            )));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().take(limit).skip(current) {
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
