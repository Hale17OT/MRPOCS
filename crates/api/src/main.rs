//! HTTP entrypoint for the Manufacturing Resource Planning service.

use actix_web::{middleware as actix_mw, web, App, HttpServer};
use chrono::Duration;
use mrp_api::{
    audit as audit_handlers, auth as auth_handlers, catalog as catalog_handlers,
    finance as finance_handlers, health, inventory as inventory_handlers, metrics,
    mrp as mrp_handlers, notifications as notif_handlers, openapi,
    org as org_handlers, procurement as procurement_handlers, production as production_handlers,
    quality as quality_handlers, reporting as reporting_handlers,
    sales as sales_handlers, scheduler, seed,
    system_params as system_params_handlers, users, AppState,
};
use mrp_auth::JwtConfig;
use mrp_common::config::AppConfig;
use mrp_crypto::KeyRing;
use std::sync::Arc;
use tracing_actix_web::TracingLogger;

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let config = AppConfig::from_env()
        .map_err(|e| io_err(e.to_string()))?;

    init_tracing(&config.log_level);

    if args.iter().any(|a| a == "--migrate-only") {
        tracing::info!("running pending migrations and exiting");
        let applied = mrp_storage::run_pending_migrations(&config.database_url)
            .map_err(|e| io_err(e.to_string()))?;
        if applied.is_empty() {
            tracing::info!("no pending migrations");
        } else {
            for name in &applied {
                tracing::info!(migration = %name, "applied");
            }
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--seed-only") {
        tracing::info!("running idempotent seed and exiting");
        let pool = mrp_storage::build_pool(&config.database_url, 2)
            .await
            .map_err(|e| io_err(e.to_string()))?;
        seed::run_idempotent_seed(&pool, &config)
            .await
            .map_err(|e| io_err(e.to_string()))?;
        return Ok(());
    }

    tracing::info!(
        bind = %config.bind,
        pool_max_size = config.pool_max_size,
        mode = %config.mode,
        "starting mrp-api",
    );

    let pool = mrp_storage::build_pool(&config.database_url, config.pool_max_size)
        .await
        .map_err(|e| io_err(e.to_string()))?;

    let prom = metrics::Metrics::new().map_err(|e| io_err(e.to_string()))?;

    let jwt = Arc::new(
        JwtConfig::new(
            &config.jwt_secret,
            "mrp.local",
            Duration::seconds(config.access_token_ttl_seconds as i64),
            Duration::seconds(config.refresh_token_ttl_seconds as i64),
        )
        .map_err(|e| io_err(e.to_string()))?,
    );

    let keyring = Arc::new(
        KeyRing::load_kek_from_path(&config.kek_path, 1).map_err(|e| io_err(e.to_string()))?,
    );

    let state = web::Data::new(AppState {
        config: config.clone(),
        pool: pool.clone(),
        metrics: prom,
        jwt,
        keyring,
    });

    // Spawn the in-process auto-cancel scheduler. Disabled when
    // `auto_cancel_interval_seconds = 0`; never spawned in test mode.
    if config.auto_cancel_enabled() {
        scheduler::spawn_auto_cancel(pool, config.auto_cancel_interval_seconds);
    }

    let bind = config.bind.clone();

    let public_openapi = state.config.public_openapi;
    HttpServer::new(move || {
        // Raise the per-request payload ceiling so the vendor-catalog CSV
        // import (capped at MAX_CSV_BODY_BYTES = 2 MiB) is accepted. The
        // CSV handler still enforces its own size and row-count caps.
        let payload_cfg = actix_web::web::PayloadConfig::new(2 * 1024 * 1024);
        let json_cfg = actix_web::web::JsonConfig::default().limit(2 * 1024 * 1024);
        App::new()
            .app_data(state.clone())
            .app_data(payload_cfg)
            .app_data(json_cfg)
            .wrap(TracingLogger::default())
            .wrap(actix_mw::NormalizePath::trim())
            .wrap(actix_mw::Compress::default())
            .wrap(actix_mw::DefaultHeaders::new().add(("X-Content-Type-Options", "nosniff")))
            .configure(health::configure)
            .configure(metrics::configure)
            .configure(move |cfg| openapi::configure_with_visibility(cfg, public_openapi))
            .configure(auth_handlers::configure)
            .configure(users::configure)
            .configure(org_handlers::configure)
            .configure(catalog_handlers::configure)
            .configure(inventory_handlers::configure)
            .configure(mrp_handlers::configure)
            .configure(procurement_handlers::configure)
            .configure(production_handlers::configure)
            .configure(quality_handlers::configure)
            .configure(finance_handlers::configure)
            .configure(notif_handlers::configure)
            .configure(reporting_handlers::configure)
            .configure(sales_handlers::configure)
            .configure(system_params_handlers::configure)
            .configure(audit_handlers::configure)
    })
    .bind(&bind)?
    .run()
    .await
}

fn io_err(msg: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Other, msg.into())
}

fn init_tracing(filter: &str) {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};

    let env_filter = EnvFilter::try_new(filter).unwrap_or_else(|_| EnvFilter::new("info"));

    let _ = tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt::layer().json().with_target(true).with_current_span(false))
        .try_init();
}
