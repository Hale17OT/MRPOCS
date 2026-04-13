//! Prometheus metrics exposed at `/metrics`.
//!
//! The service registers a static `mrp_build_info` gauge (always == 1) so
//! `/metrics` is non-empty even before the first request — this lets
//! scrape configs verify the endpoint without waiting for traffic. Real
//! domain counters are added in subsequent phases (auth attempts, MRP run
//! count, three-way-match outcomes, etc.).

use actix_web::{get, web, HttpResponse};
use prometheus::{Encoder, IntCounterVec, IntGaugeVec, Opts, Registry, TextEncoder};
use thiserror::Error;

use crate::AppState;

#[derive(Debug, Error)]
pub enum MetricsError {
    #[error("prometheus registration failed: {0}")]
    Register(String),
}

#[derive(Clone)]
pub struct Metrics {
    pub registry: Registry,
    pub http_requests_total: IntCounterVec,
    pub build_info: IntGaugeVec,
}

impl Metrics {
    pub fn new() -> Result<Self, MetricsError> {
        let registry = Registry::new();

        let http_requests_total = IntCounterVec::new(
            Opts::new(
                "mrp_http_requests_total",
                "Total HTTP requests served, labelled by route and status.",
            ),
            &["route", "status"],
        )
        .map_err(|e| MetricsError::Register(e.to_string()))?;

        let build_info = IntGaugeVec::new(
            Opts::new(
                "mrp_build_info",
                "Static service metadata; value is always 1.",
            ),
            &["version", "service"],
        )
        .map_err(|e| MetricsError::Register(e.to_string()))?;

        build_info
            .with_label_values(&[env!("CARGO_PKG_VERSION"), "mrp-api"])
            .set(1);

        registry
            .register(Box::new(http_requests_total.clone()))
            .map_err(|e| MetricsError::Register(e.to_string()))?;
        registry
            .register(Box::new(build_info.clone()))
            .map_err(|e| MetricsError::Register(e.to_string()))?;

        Ok(Self { registry, http_requests_total, build_info })
    }
}

#[utoipa::path(
    get,
    path = "/metrics",
    tag = "system",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Prometheus exposition format.", content_type = "text/plain; version=0.0.4"),
        (status = 401, description = "Missing or invalid bearer token.")
    )
)]
#[get("/metrics")]
pub async fn metrics_endpoint(
    state: web::Data<AppState>,
    principal: crate::middleware::Principal,
) -> Result<HttpResponse, mrp_common::error::ApiError> {
    // Restrict scrape to `system:read` so only the SystemAdmin role (the
    // only grant of this permission in the shipped grid) can pull metrics.
    principal.require(mrp_auth::Permission::new(
        mrp_auth::Domain::System,
        mrp_auth::Action::Read,
    ))?;
    let mut buf = Vec::new();
    let encoder = TextEncoder::new();
    let families = state.metrics.registry.gather();
    if let Err(e) = encoder.encode(&families, &mut buf) {
        tracing::error!(error = %e, "failed to encode metrics");
        return Ok(HttpResponse::InternalServerError().body("metrics encode failure"));
    }
    Ok(HttpResponse::Ok()
        .content_type("text/plain; version=0.0.4")
        .body(buf))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(metrics_endpoint);
}
