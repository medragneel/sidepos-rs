use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("insufficient stock for '{name}': have {available}, need {requested}")]
    InsufficientStock { name: String, available: i64, requested: i64 },
    #[error("payment of {paid} does not cover total {total}")]
    Underpaid { paid: i64, total: i64 },
    #[error("permission denied: {0}")]
    Forbidden(&'static str),
    #[error("wrong name or PIN")]
    BadCredentials,
    #[error("wrong name or recovery code")]
    BadRecovery,
    #[error("too many failed attempts, try again in a minute")]
    Locked,
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("database integrity check failed: {0}")]
    Integrity(String),
}

pub type Result<T> = std::result::Result<T, Error>;
