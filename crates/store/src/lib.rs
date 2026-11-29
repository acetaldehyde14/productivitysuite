//! SQLite storage for the whole app.
//!
//! One file holds everything. Migrations live in `migrations/` and run on
//! open. Queries use runtime binding for now; switch hot paths to the
//! compile time checked `query!` macros once the schema settles.

mod audit;
mod db;
mod jobs;
mod settings;

pub use audit::{Actor, AuditEntry};
pub use db::Db;
pub use jobs::{Job, JobHandler, JobQueue, JobStatus, Worker};

/// Current time as Unix milliseconds. All stored times use this unit.
pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn db_err(e: sqlx::Error) -> ps_core::Error {
    ps_core::Error::Database(e.to_string())
}
