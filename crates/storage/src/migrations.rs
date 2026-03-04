//! Embedded migration runner.
//!
//! Migrations live at `/repo/migrations` and are baked into the binary at
//! compile time via `diesel_migrations::embed_migrations!`. The runner uses
//! the sync `diesel::PgConnection` because `diesel_migrations` does not yet
//! support `diesel-async`; this is intentional — migrations run once at boot
//! before the async pool is opened.

use diesel::pg::PgConnection;
use diesel::prelude::*;
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use thiserror::Error;

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../../migrations");

#[derive(Debug, Error)]
pub enum MigrationError {
    #[error("could not connect to database: {0}")]
    Connection(String),
    #[error("migration failed: {0}")]
    Run(String),
}

/// Apply every pending migration. Idempotent — already-applied migrations
/// are skipped by `diesel_migrations`.
pub fn run_pending_migrations(database_url: &str) -> Result<Vec<String>, MigrationError> {
    let mut conn = PgConnection::establish(database_url)
        .map_err(|e| MigrationError::Connection(e.to_string()))?;
    let applied = conn
        .run_pending_migrations(MIGRATIONS)
        .map_err(|e| MigrationError::Run(e.to_string()))?;
    Ok(applied.into_iter().map(|v| v.to_string()).collect())
}
