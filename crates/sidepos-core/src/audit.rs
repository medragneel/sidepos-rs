//! Read access to the audit trail. Rows are written by the operations themselves, in the same
//! transaction as the change they describe, and the table is append-only (migration 008).

use crate::users::Permission;
use crate::{Database, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub id: i64,
    /// Local time, `YYYY-MM-DD HH:MM:SS`.
    pub at: String,
    pub action: String,
    pub detail: String,
    /// Who did it; `None` for system actions or rows from before logins existed.
    pub actor: Option<String>,
}

impl Database {
    /// Newest first. `action` filters to one kind of event (see `audit_actions`).
    pub fn audit_entries(&self, action: Option<&str>, limit: i64) -> Result<Vec<AuditEntry>> {
        self.require(Permission::ViewAudit, "viewing the audit log")?;
        let mut st = self.conn.prepare(
            "SELECT a.id, strftime('%Y-%m-%d %H:%M:%S', a.created_at, 'localtime'), a.action, a.detail, u.name
             FROM audit_log a LEFT JOIN users u ON u.id = a.actor_id
             WHERE (?1 IS NULL OR a.action = ?1)
             ORDER BY a.id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(rusqlite::params![action, limit], |r| {
            Ok(AuditEntry { id: r.get(0)?, at: r.get(1)?, action: r.get(2)?, detail: r.get(3)?, actor: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Distinct event kinds present in the log, for a filter dropdown.
    pub fn audit_actions(&self) -> Result<Vec<String>> {
        self.require(Permission::ViewAudit, "viewing the audit log")?;
        let mut st = self.conn.prepare("SELECT DISTINCT action FROM audit_log ORDER BY action")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
