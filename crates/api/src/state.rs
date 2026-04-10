//! Shared application state mounted on every Actix request.

use std::sync::Arc;

use mrp_auth::JwtConfig;
use mrp_common::config::AppConfig;
use mrp_crypto::KeyRing;
use mrp_storage::DbPool;

use crate::metrics::Metrics;

pub struct AppState {
    pub config: AppConfig,
    pub pool: DbPool,
    pub metrics: Metrics,
    pub jwt: Arc<JwtConfig>,
    pub keyring: Arc<KeyRing>,
}
