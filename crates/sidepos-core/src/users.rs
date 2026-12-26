use crate::{Database, Error, Result};
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::Argon2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner,
    Manager,
    Cashier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Sell,
    OpenShift,
    CloseShift,
    Refund,
    ManageProducts,
    ManageSettings,
    ManageUsers,
    ViewReports,
    Restore,
    Discount,
    ViewAudit,
    SellOnCredit,
    ManageCustomers,
    ReceivePayment,
    AdjustDebt,
    ManagePurchasing,
    PaySuppliers,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Manager => "manager",
            Role::Cashier => "cashier",
        }
    }
    fn parse(s: &str) -> Role {
        match s {
            "owner" => Role::Owner,
            "manager" => Role::Manager,
            _ => Role::Cashier,
        }
    }
    pub fn can(self, p: Permission) -> bool {
        use Permission::*;
        match self {
            Role::Owner => true,
            Role::Manager => matches!(p, Sell | OpenShift | CloseShift | Refund | ManageProducts | ViewReports | Discount | SellOnCredit | ManageCustomers | ReceivePayment | ManagePurchasing | PaySuppliers),
            Role::Cashier => matches!(p, Sell | OpenShift | ReceivePayment),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub role: Role,
    pub active: bool,
}

const MAX_ATTEMPTS: i64 = 5;
const LOCK_SECONDS: i64 = 60;

pub(crate) fn validate_pin(pin: &str) -> Result<()> {
    if (4..=8).contains(&pin.len()) && pin.chars().all(|c| c.is_ascii_digit()) {
        Ok(())
    } else {
        Err(Error::Invalid("PIN must be 4 to 8 digits".into()))
    }
}

pub(crate) fn hash_pin(pin: &str) -> Result<String> {
    // Random salt is generated internally (getrandom); result is a self-describing PHC string.
    let hash: PasswordHash = Argon2::default()
        .hash_password(pin.as_bytes())
        .map_err(|e| Error::Invalid(format!("hash error: {e}")))?;
    Ok(hash.to_string())
}

/// True if `secret` matches a stored Argon2 PHC string.
pub(crate) fn verify_hash(hash: &str, secret: &str) -> bool {
    hash.parse::<PasswordHash>()
        .map(|h| Argon2::default().verify_password(secret.as_bytes(), &h).is_ok())
        .unwrap_or(false)
}

impl Database {
    /// Counts a wrong PIN and locks the account after `MAX_ATTEMPTS` failures.
    pub(crate) fn note_pin_failure(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE users SET failed_attempts = failed_attempts + 1,
                locked_until = CASE WHEN failed_attempts + 1 >= ?2
                    THEN strftime('%Y-%m-%dT%H:%M:%fZ','now', '+' || ?3 || ' seconds') ELSE locked_until END
             WHERE id = ?1",
            rusqlite::params![id, MAX_ATTEMPTS, LOCK_SECONDS],
        )?;
        Ok(())
    }

    /// Permission check against the logged-in user. No login (None) means unrestricted.
    pub(crate) fn require(&self, p: Permission, what: &'static str) -> Result<()> {
        match self.actor {
            Some((_, role)) if !role.can(p) => Err(Error::Forbidden(what)),
            _ => Ok(()),
        }
    }

    pub fn current_user(&self) -> Option<i64> {
        self.actor.map(|(id, _)| id)
    }

    pub fn has_users(&self) -> Result<bool> {
        Ok(self.conn.query_row("SELECT count(*) FROM users", [], |r| r.get::<_, i64>(0))? > 0)
    }

    /// Creates a user. The very first user must be an owner and needs no login; after that
    /// only someone allowed to manage users may create accounts.
    pub fn create_user(&mut self, name: &str, pin: &str, role: Role) -> Result<i64> {
        if self.has_users()? {
            self.require(Permission::ManageUsers, "managing users")?;
            if self.actor.is_none() {
                return Err(Error::Forbidden("log in to manage users"));
            }
        } else if role != Role::Owner {
            return Err(Error::Invalid("the first user must be the owner".into()));
        }
        if name.trim().is_empty() {
            return Err(Error::Invalid("name is required".into()));
        }
        validate_pin(pin)?;
        let hash = hash_pin(pin)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO users (name, pin_hash, role) VALUES (?1, ?2, ?3)",
            rusqlite::params![name.trim(), hash, role.as_str()],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
                Error::Invalid("a user with that name already exists".into())
            }
            e => e.into(),
        })?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('user_created', ?1)",
            [format!("user={id} name={} role={}", name.trim(), role.as_str())],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn list_users(&self) -> Result<Vec<User>> {
        let mut st = self.conn.prepare("SELECT id, name, role, active FROM users ORDER BY name")?;
        let rows = st.query_map([], |r| {
            Ok(User { id: r.get(0)?, name: r.get(1)?, role: Role::parse(&r.get::<_, String>(2)?), active: r.get::<_, i64>(3)? != 0 })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Verifies the PIN, applies lockout after repeated failures, and sets the session actor.
    pub fn login(&mut self, name: &str, pin: &str) -> Result<User> {
        let row = self.conn.query_row(
            "SELECT id, name, pin_hash, role, active, locked_until > strftime('%Y-%m-%dT%H:%M:%fZ','now')
             FROM users WHERE name = ?1",
            [name.trim()],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?, r.get::<_, Option<i64>>(5)?)),
        );
        let Ok((id, uname, hash, role, active, locked)) = row else {
            // Unknown user: still burn a hash so timing doesn't reveal which names exist.
            let _ = hash_pin(pin);
            return Err(Error::BadCredentials);
        };
        if active == 0 {
            return Err(Error::BadCredentials);
        }
        if locked == Some(1) {
            return Err(Error::Locked);
        }
        let ok = hash
            .parse::<PasswordHash>()
            .map(|h| Argon2::default().verify_password(pin.as_bytes(), &h).is_ok())
            .unwrap_or(false);
        if !ok {
            self.conn.execute(
                "UPDATE users SET failed_attempts = failed_attempts + 1,
                    locked_until = CASE WHEN failed_attempts + 1 >= ?2
                        THEN strftime('%Y-%m-%dT%H:%M:%fZ','now', '+' || ?3 || ' seconds') ELSE locked_until END
                 WHERE id = ?1",
                rusqlite::params![id, MAX_ATTEMPTS, LOCK_SECONDS],
            )?;
            return Err(Error::BadCredentials);
        }
        self.conn.execute("UPDATE users SET failed_attempts = 0, locked_until = NULL WHERE id = ?1", [id])?;
        let role = Role::parse(&role);
        self.set_actor(Some((id, role)))?;
        self.conn.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('login', ?1)",
            [format!("user={id}")],
        )?;
        Ok(User { id, name: uname, role, active: true })
    }

    pub fn logout(&mut self) -> Result<()> {
        self.set_actor(None)
    }

    fn set_actor(&mut self, actor: Option<(i64, Role)>) -> Result<()> {
        self.conn.execute("UPDATE session_actor SET user_id = ?1", [actor.map(|a| a.0)])?;
        self.actor = actor;
        Ok(())
    }

    pub fn set_user_active(&mut self, user_id: i64, active: bool) -> Result<()> {
        self.require(Permission::ManageUsers, "managing users")?;
        if !active {
            if self.current_user() == Some(user_id) {
                return Err(Error::Invalid("you cannot deactivate yourself".into()));
            }
            // Never lock the business out of its last active owner.
            let owners: i64 = self.conn.query_row(
                "SELECT count(*) FROM users WHERE role='owner' AND active=1 AND id <> ?1",
                [user_id],
                |r| r.get(0),
            )?;
            let target_is_owner: bool = self
                .conn
                .query_row("SELECT role = 'owner' FROM users WHERE id = ?1", [user_id], |r| r.get(0))
                .map_err(|_| Error::NotFound(format!("user {user_id}")))?;
            if target_is_owner && owners == 0 {
                return Err(Error::Invalid("cannot deactivate the last active owner".into()));
            }
        }
        self.conn.execute("UPDATE users SET active = ?1 WHERE id = ?2", rusqlite::params![active as i64, user_id])?;
        self.conn.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('user_active_changed', ?1)",
            [format!("user={user_id} active={active}")],
        )?;
        Ok(())
    }

    pub fn change_pin(&mut self, user_id: i64, new_pin: &str) -> Result<()> {
        if self.current_user() != Some(user_id) {
            self.require(Permission::ManageUsers, "changing another user's PIN")?;
        }
        validate_pin(new_pin)?;
        let hash = hash_pin(new_pin)?;
        let n = self.conn.execute(
            "UPDATE users SET pin_hash = ?1, failed_attempts = 0, locked_until = NULL WHERE id = ?2",
            rusqlite::params![hash, user_id],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("user {user_id}")));
        }
        self.conn.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('pin_changed', ?1)",
            [format!("user={user_id}")],
        )?;
        Ok(())
    }
}
