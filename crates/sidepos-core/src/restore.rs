//! Restoring a backup into the live database.
//!
//! Safety design:
//! 1. The backup is validated read-only first (valid SQLite, sidePos tables, integrity check,
//!    not newer than this app). A bad file never touches live data.
//! 2. The current data is copied to a verified `before-restore-*.db` safety file.
//! 3. Data is copied in with SQLite's online backup API, which commits atomically: after a crash
//!    you have either the old data or the new data, never a mix.
//! 4. Older backups are migrated to the current schema; the result is integrity-checked.

use crate::users::Permission;
use crate::{db::MIGRATIONS, Database, Error, Result};
use rusqlite::{backup::Backup, Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct RestoreOutcome {
    /// Verified copy of the data that was replaced. Keep it until you are sure the restore is right.
    pub safety_copy: PathBuf,
}

fn invalid(msg: &str) -> Error {
    Error::Invalid(format!("not a usable sidePos backup: {msg}"))
}

/// Read-only validation of a candidate backup file. Returns its schema version.
fn validate_backup(path: &Path) -> Result<i64> {
    if !path.is_file() {
        return Err(Error::Invalid(format!("backup file not found: {}", path.display())));
    }
    let src = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| invalid("cannot open as a database"))?;
    let integrity: String = src
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|_| invalid("file is not a SQLite database or is damaged"))?;
    if integrity != "ok" {
        return Err(invalid("integrity check failed (the file is damaged)"));
    }
    let tables: i64 = src
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table'
             AND name IN ('products','sales','sale_items','payments','stock_movements')",
            [],
            |r| r.get(0),
        )
        .map_err(|_| invalid("cannot read tables"))?;
    if tables != 5 {
        return Err(invalid("this is not a sidePos database"));
    }
    let version: i64 = src.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 1 {
        return Err(invalid("unknown schema version"));
    }
    if version as usize > MIGRATIONS.len() {
        return Err(Error::Invalid(format!(
            "this backup is from a newer sidePos (schema v{version}); update the app first"
        )));
    }
    Ok(version)
}

impl Database {
    pub fn restore_from_backup(&mut self, backup: impl AsRef<Path>, safety_dir: impl AsRef<Path>) -> Result<RestoreOutcome> {
        self.require(Permission::Restore, "restoring backups")?;
        let backup = backup.as_ref();
        validate_backup(backup)?;

        // Refuse to "restore" the live file onto itself.
        let live: Option<String> = self
            .conn
            .query_row("SELECT file FROM pragma_database_list WHERE name='main'", [], |r| r.get(0))
            .ok();
        if let (Some(live), Ok(b)) = (live.filter(|l| !l.is_empty()), backup.canonicalize()) {
            if Path::new(&live).canonicalize().map(|l| l == b).unwrap_or(false) {
                return Err(Error::Invalid("that is the live database, choose a backup file".into()));
            }
        }

        // Nothing has been changed yet; if the safety copy fails we stop here.
        let safety_copy = self.backup_with_prefix(safety_dir, "before-restore")?;

        {
            let src = Connection::open_with_flags(backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let bk = Backup::new(&src, &mut self.conn)?;
            bk.run_to_completion(256, Duration::ZERO, None)?;
        }

        // The copied pages carry the backup's journal mode and schema version.
        let _: String = self.conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        self.actor = None;
        self.migrate()?;
        self.conn.execute("UPDATE session_actor SET user_id = NULL", [])?;
        self.conn.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('backup_restored', ?1)",
            [format!(
                "from={} safety={}",
                backup.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                safety_copy.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            )],
        )?;
        self.verify_integrity()?;
        Ok(RestoreOutcome { safety_copy })
    }

    pub fn journal_mode(&self) -> Result<String> {
        Ok(self.conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?)
    }
}
