//! Liveness (`/healthz`) and readiness (`/readyz`) probes.
//!
//! * `/healthz` returns `200 OK` whenever the process is responsive. No
//!   downstream checks; the moment Actix can answer requests the container
//!   is alive enough for the orchestrator.
//! * `/readyz` additionally pings the database and reports the deployed
//!   schema version. It returns `503 Service Unavailable` while the database
//!   is unreachable so cold-start traffic is held off until migrations finish.

use actix_web::{get, web, HttpResponse};
use diesel::sql_types::{Text, Timestamptz};
use diesel_async::RunQueryDsl;
use serde::Serialize;
use utoipa::ToSchema;

use crate::AppState;

#[derive(Serialize, ToSchema)]
pub struct LivenessResponse {
    pub status: &'static str,
}

#[derive(Serialize, ToSchema)]
pub struct ReadinessResponse {
    /// Overall readiness flag.
    pub ready: bool,
    /// `ok` when the database accepted a trivial query.
    pub database: &'static str,
    /// Description of the deployed schema baseline.
    pub schema_version: Option<String>,
}

#[utoipa::path(
    get,
    path = "/healthz",
    tag = "system",
    responses(
        (status = 200, description = "Process is alive.", body = LivenessResponse)
    )
)]
#[get("/healthz")]
pub async fn healthz() -> HttpResponse {
    HttpResponse::Ok().json(LivenessResponse { status: "ok" })
}

#[derive(diesel::QueryableByName)]
struct SchemaVersionRow {
    #[diesel(sql_type = Text)]
    description: String,
    #[diesel(sql_type = Timestamptz)]
    #[allow(dead_code)]
    applied_at: chrono::DateTime<chrono::Utc>,
}

#[utoipa::path(
    get,
    path = "/readyz",
    tag = "system",
    responses(
        (status = 200, description = "Service is ready to accept traffic.", body = ReadinessResponse),
        (status = 503, description = "Database is unreachable or migrations are not applied.", body = ReadinessResponse)
    )
)]
#[get("/readyz")]
pub async fn readyz(state: web::Data<AppState>) -> HttpResponse {
    let mut conn = match state.pool.get().await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "readyz: pool acquire failed");
            return HttpResponse::ServiceUnavailable().json(ReadinessResponse {
                ready: false,
                database: "unreachable",
                schema_version: None,
            });
        }
    };

    let row = diesel::sql_query(
        "SELECT description, applied_at FROM schema_version WHERE id = 1",
    )
    .get_result::<SchemaVersionRow>(&mut *conn)
    .await;

    match row {
        Ok(r) => HttpResponse::Ok().json(ReadinessResponse {
            ready: true,
            database: "ok",
            schema_version: Some(r.description),
        }),
        Err(e) => {
            tracing::warn!(error = %e, "readyz: schema_version query failed");
            HttpResponse::ServiceUnavailable().json(ReadinessResponse {
                ready: false,
                database: "query_failed",
                schema_version: None,
            })
        }
    }
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(healthz).service(readyz);
}
