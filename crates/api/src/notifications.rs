//! Phase 10 in-app notification endpoints.

use actix_web::{get, post, web, HttpResponse};
use chrono::Utc;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_storage::repos::notifications as notif_repo;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::middleware::Principal;
use crate::AppState;

#[derive(Debug, Deserialize, IntoParams)]
pub struct ListNotificationsQuery {
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default = "default_limit")]
    pub limit: i64,
}
fn default_limit() -> i64 { 100 }

#[utoipa::path(
    get, path = "/notifications", tag = "notifications",
    security(("bearer" = [])),
    params(ListNotificationsQuery),
    responses((status = 200, description = "Notifications for the current user."))
)]
#[get("/notifications")]
pub async fn list(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<ListNotificationsQuery>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Notifications, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = notif_repo::list_for_user(&mut conn, principal.user_id, q.unread_only, q.limit.min(500))
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(rows))
}

#[utoipa::path(
    post, path = "/notifications/{id}/read", tag = "notifications",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Notification id")),
    responses(
        (status = 204, description = "Marked as read."),
        (status = 404, description = "Notification not found or already read.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/notifications/{id}/read")]
pub async fn mark_read(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Notifications, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let n = notif_repo::mark_read(&mut conn, path.into_inner(), principal.user_id, Utc::now())
        .await
        .map_err(ApiError::from)?;
    if n == 0 {
        return Err(ApiError::not_found("notification"));
    }
    Ok(HttpResponse::NoContent().finish())
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(list).service(mark_read);
}
