//! Configuration loaded from environment variables.
//!
//! All keys are prefixed `MRP_`. Missing values fall back to safe defaults
//! that allow the container to boot in a cold environment; production
//! deployments override the relevant secrets.

use figment::{providers::Env, Figment};
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    /// Bind address for the HTTP server.
    #[serde(default = "default_bind")]
    pub bind: String,
    /// Postgres connection URL.
    #[serde(default = "default_database_url")]
    pub database_url: String,
    /// Maximum connection-pool size.
    #[serde(default = "default_pool_size")]
    pub pool_max_size: u32,
    /// Path to the AES-256 key encrypting key (KEK).
    #[serde(default = "default_kek_path")]
    pub kek_path: PathBuf,
    /// JWT signing key (HMAC-SHA-256). Must be at least 32 bytes.
    #[serde(default = "default_jwt_secret")]
    pub jwt_secret: String,
    /// Access-token TTL in seconds. Default 28800 (8 hours).
    #[serde(default = "default_access_ttl")]
    pub access_token_ttl_seconds: u64,
    /// Refresh-token TTL in seconds. Default 2592000 (30 days).
    #[serde(default = "default_refresh_ttl")]
    pub refresh_token_ttl_seconds: u64,
    /// Bcrypt cost. Default 12.
    #[serde(default = "default_bcrypt_cost")]
    pub bcrypt_cost: u32,
    /// Maximum failed login attempts before lockout.
    #[serde(default = "default_max_attempts")]
    pub max_login_attempts: u32,
    /// Lockout duration in seconds.
    #[serde(default = "default_lockout_secs")]
    pub lockout_duration_seconds: u64,
    /// Whether the OpenAPI spec is anonymously readable.
    #[serde(default)]
    pub public_openapi: bool,
    /// Mode dispatched by entrypoint: `server` or `tests`.
    #[serde(default = "default_mode")]
    pub mode: String,
    /// Log level filter, e.g. "info", "info,mrp_api=debug".
    #[serde(default = "default_log_level")]
    pub log_level: String,
    /// Interval (seconds) for the in-process auto-cancel scheduler.
    /// Set to 0 to disable. Default 300 (5 minutes).
    #[serde(default = "default_auto_cancel_interval")]
    pub auto_cancel_interval_seconds: u64,
}

impl AppConfig {
    /// True iff the in-process auto-cancel scheduler should run.
    pub fn auto_cancel_enabled(&self) -> bool {
        self.auto_cancel_interval_seconds > 0 && self.mode == "server"
    }
}

fn default_bind() -> String { "0.0.0.0:3000".into() }
fn default_database_url() -> String { "postgres://mrp:mrp@postgres:5432/mrp".into() }
fn default_pool_size() -> u32 { 16 }
fn default_kek_path() -> PathBuf { PathBuf::from("/var/lib/mrp/kek.bin") }
fn default_jwt_secret() -> String { "change-me-please-this-is-not-a-production-secret".into() }
fn default_access_ttl() -> u64 { 8 * 60 * 60 }
fn default_refresh_ttl() -> u64 { 30 * 24 * 60 * 60 }
fn default_bcrypt_cost() -> u32 { 12 }
fn default_max_attempts() -> u32 { 5 }
fn default_lockout_secs() -> u64 { 30 * 60 }
fn default_mode() -> String { "server".into() }
fn default_log_level() -> String { "info".into() }
fn default_auto_cancel_interval() -> u64 { 300 }

impl AppConfig {
    pub fn from_env() -> Result<Self, figment::Error> {
        Figment::new()
            .merge(Env::prefixed("MRP_"))
            .extract()
    }

    pub fn access_ttl(&self) -> Duration {
        Duration::from_secs(self.access_token_ttl_seconds)
    }

    pub fn refresh_ttl(&self) -> Duration {
        Duration::from_secs(self.refresh_token_ttl_seconds)
    }

    pub fn lockout_duration(&self) -> Duration {
        Duration::from_secs(self.lockout_duration_seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_when_env_unset() {
        // figment with no providers gives empty source; defaults kick in.
        let cfg = Figment::new().extract::<AppConfig>().unwrap();
        assert_eq!(cfg.bind, "0.0.0.0:3000");
        assert_eq!(cfg.access_token_ttl_seconds, 8 * 60 * 60);
        assert_eq!(cfg.refresh_token_ttl_seconds, 30 * 24 * 60 * 60);
        assert_eq!(cfg.bcrypt_cost, 12);
        assert_eq!(cfg.max_login_attempts, 5);
    }
}
