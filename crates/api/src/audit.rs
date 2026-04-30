//! Append-only audit log query endpoint.
//!
//! Backed by the immutable `audit_log` table populated by every state-
//! changing service. Reading requires the `audit:read` permission, which
//! only `SystemAdmin` holds in the shipped grid.

use actix_web::{get, web, HttpResponse};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::middleware::Principal;
use crate::AppState;

#[derive(Debug, Deserialize, IntoParams)]
pub struct AuditQuery {
    pub table_name: Option<String>,
    pub actor_user_id: Option<i64>,
    pub action: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: i64,
}
fn default_limit() -> i64 {
    100
}

#[utoipa::path(
    get, path = "/audit/events", tag = "system",
    security(("bearer" = [])),
    params(AuditQuery),
    responses((status = 200, description = "Audit-log rows, newest first, capped at 500."))
)]
#[get("/audit/events")]
pub async fn list_events(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<AuditQuery>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Audit, Action::Read))?;
    use mrp_storage::schema::audit_log;
    let mut conn = state.pool.get().await.map_err(|e| {
        ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
    })?;

    #[derive(diesel::QueryableByName, serde::Serialize)]
    struct Row {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        id: i64,
        #[diesel(sql_type = diesel::sql_types::Timestamptz)]
        occurred_at: chrono::DateTime<chrono::Utc>,
        #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
        actor_user_id: Option<i64>,
        #[diesel(sql_type = diesel::sql_types::Text)]
        table_name: String,
        #[diesel(sql_type = diesel::sql_types::Text)]
        record_pk: String,
        #[diesel(sql_type = diesel::sql_types::Text)]
        action: String,
    }

    let mut base = audit_log::table.into_boxed();
    if let Some(t) = &q.table_name {
        base = base.filter(audit_log::table_name.eq(t.clone()));
    }
    if let Some(u) = q.actor_user_id {
        base = base.filter(audit_log::actor_user_id.eq(u));
    }
    if let Some(a) = &q.action {
        base = base.filter(audit_log::action.eq(a.clone()));
    }
    let capped = q.limit.clamp(1, 500);
    let rows = base
        .order(audit_log::occurred_at.desc())
        .limit(capped)
        .select((
            audit_log::id,
            audit_log::occurred_at,
            audit_log::actor_user_id,
            audit_log::table_name,
            audit_log::record_pk,
            audit_log::action,
        ))
        .load::<(
            i64,
            chrono::DateTime<chrono::Utc>,
            Option<i64>,
            String,
            String,
            String,
        )>(&mut conn)
        .await
        .map_err(ApiError::from)?;
    let json: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(id, occurred_at, actor, table, pk, action)| {
            serde_json::json!({
                "id": id,
                "occurred_at": mrp_common::datetime::render_datetime(occurred_at),
                "actor_user_id": actor,
                "table_name": table,
                "record_pk": pk,
                "action": action,
            })
        })
        .collect();
    Ok(HttpResponse::Ok().json(json))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(list_events);
}
