//! Owner PIN recovery without any cloud: a one-time recovery code, shown once, stored only as an
//! Argon2 hash. Using the code sets a new PIN and immediately issues a fresh code.

use crate::users::{hash_pin, validate_pin, verify_hash, Role};
use crate::{Database, Error, Result};

const MAX_RECOVERY_ATTEMPTS: i64 = 5;
const RECOVERY_LOCK_MINUTES: i64 = 15;

/// Uppercase alphanumerics only, so "ab12c-..." and "AB12C ..." are the same code.
fn normalize(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

impl Database {
    /// 80 random bits from SQLite's OS-seeded generator, as `XXXXX-XXXXX-XXXXX-XXXXX`.
    fn generate_recovery_code(&self) -> Result<String> {
        let hex: String = self.conn.query_row("SELECT upper(hex(randomblob(10)))", [], |r| r.get(0))?;
        Ok(hex.as_bytes().chunks(5).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-"))
    }

    /// For the logged-in owner: replaces any existing recovery code with a new one.
    /// Requires the owner's PIN again, so someone at an unattended screen cannot mint a code.
    /// The code is returned once and never stored in clear.
    pub fn new_recovery_code(&mut self, pin: &str) -> Result<String> {
        let Some((id, Role::Owner)) = self.actor else {
            return Err(Error::Forbidden("only a logged-in owner can create a recovery code"));
        };
        let (hash, locked): (String, Option<i64>) = self.conn.query_row(
            "SELECT pin_hash, locked_until > strftime('%Y-%m-%dT%H:%M:%fZ','now') FROM users WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if locked == Some(1) {
            return Err(Error::Locked);
        }
        if !verify_hash(&hash, pin) {
            self.note_pin_failure(id)?;
            return Err(Error::BadCredentials);
        }
        let code = self.generate_recovery_code()?;
        let code_hash = hash_pin(&normalize(&code))?;
        self.conn.execute(
            "UPDATE users SET recovery_hash = ?1, recovery_failed = 0, recovery_locked_until = NULL WHERE id = ?2",
            rusqlite::params![code_hash, id],
        )?;
        self.conn.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('recovery_code_issued', ?1)",
            [format!("user={id}")],
        )?;
        Ok(code)
    }

    /// Forgot-PIN flow (no login needed). On success the PIN is replaced, any lockout is cleared and
    /// a NEW recovery code is returned; the old one stops working. The new PIN is validated before
    /// the code is checked, so a typo in the PIN does not burn the code.
    pub fn reset_pin_with_recovery(&mut self, name: &str, code: &str, new_pin: &str) -> Result<String> {
        validate_pin(new_pin)?;
        let row = self.conn.query_row(
            "SELECT id, role, active, recovery_hash,
                    recovery_locked_until > strftime('%Y-%m-%dT%H:%M:%fZ','now')
             FROM users WHERE name = ?1",
            [name.trim()],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<i64>>(4)?)),
        );
        let (id, role, active, hash, locked) = match row {
            Ok((id, role, active, Some(hash), locked)) if role == "owner" && active == 1 => (id, role, active, hash, locked),
            _ => {
                // Unknown name, not an owner, inactive, or no code on file: same answer and similar timing.
                let _ = hash_pin(code);
                return Err(Error::BadRecovery);
            }
        };
        let _ = (role, active);
        if locked == Some(1) {
            return Err(Error::Invalid(format!(
                "too many recovery attempts, try again in {RECOVERY_LOCK_MINUTES} minutes"
            )));
        }
        if !verify_hash(&hash, &normalize(code)) {
            self.conn.execute(
                "UPDATE users SET recovery_failed = recovery_failed + 1,
                    recovery_locked_until = CASE WHEN recovery_failed + 1 >= ?2
                        THEN strftime('%Y-%m-%dT%H:%M:%fZ','now', '+' || ?3 || ' minutes') ELSE recovery_locked_until END
                 WHERE id = ?1",
                rusqlite::params![id, MAX_RECOVERY_ATTEMPTS, RECOVERY_LOCK_MINUTES],
            )?;
            return Err(Error::BadRecovery);
        }

        let new_code = self.generate_recovery_code()?;
        let pin_hash = hash_pin(new_pin)?;
        let code_hash = hash_pin(&normalize(&new_code))?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE users SET pin_hash = ?1, failed_attempts = 0, locked_until = NULL,
                    recovery_hash = ?2, recovery_failed = 0, recovery_locked_until = NULL
             WHERE id = ?3",
            rusqlite::params![pin_hash, code_hash, id],
        )?;
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('pin_reset_with_recovery', ?1)",
            [format!("user={id}")],
        )?;
        tx.commit()?;
        Ok(new_code)
    }

    /// Whether this owner has a recovery code on file (for a reminder in Settings).
    pub fn has_recovery_code(&self, user_id: i64) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT recovery_hash IS NOT NULL FROM users WHERE id = ?1",
            [user_id],
            |r| r.get::<_, i64>(0),
        )? == 1)
    }
}
