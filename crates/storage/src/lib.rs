//! Persistence layer: Diesel schema, connection pool, migration runner.
//!
//! Phase 1 wires up the async connection pool and the embedded migration
//! runner. Schema modules per domain are added in subsequent phases.

pub mod migrations;
pub mod models;
pub mod pool;
pub mod repos;
pub mod schema;

pub use migrations::{run_pending_migrations, MigrationError};
pub use pool::{DbPool, DbConn, PoolError, build_pool};
