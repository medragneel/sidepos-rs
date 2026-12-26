//! sidePos core: local-first domain logic and SQLite persistence.
//! No network access, no UI dependencies.

pub mod audit;
pub mod categories;
pub mod csvio;
pub mod customers;
pub mod db;
pub mod error;
pub mod i18n;
pub mod labels;
pub mod model;
pub mod pay;
pub mod pdf;
pub mod printing;
pub mod raster;
pub mod products;
pub mod purchasing;
pub mod stocktake;
pub mod zreport;
pub mod receipt;
pub mod refunds;
pub mod recovery;
pub mod reports;
pub mod restore;
pub mod sales;
pub mod users;
pub mod shifts;
pub mod tax;

pub use db::Database;
pub use error::{Error, Result};
