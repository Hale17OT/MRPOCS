//! Phase 11 system parameter endpoints.

use actix_web::{get, put, web, HttpResponse};
use chrono::Utc;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_storage::repos::system_params as sp_repo;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::middleware::Principal;
use crate::AppState;

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateParamRequest {
    pub value: serde_json::Value,
}

#[utoipa::path(
    get, path = "/system-params", tag = "system-params",
    security(("bearer" = [])),
    responses((status = 200, description = "All system parameters."))
)]
#[get("/system-params")]
pub async fn list_params(
    state: web::Data<AppState>,
    principal: Principal,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::SystemParams, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = sp_repo::list(&mut conn).await.map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(rows))
}

#[utoipa::path(
    get, path = "/system-params/{code}", tag = "system-params",
    security(("bearer" = [])),
    params(("code" = String, Path, description = "Parameter code")),
    responses(
        (status = 200, description = "Parameter."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/system-params/{code}")]
pub async fn get_param(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<String>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::SystemParams, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = sp_repo::find_by_code(&mut conn, &path.into_inner())
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("parameter"))?;
    Ok(HttpResponse::Ok().json(row))
}

#[utoipa::path(
    put, path = "/system-params/{code}", tag = "system-params",
    security(("bearer" = [])),
    params(("code" = String, Path, description = "Parameter code")),
    request_body = UpdateParamRequest,
    responses(
        (status = 200, description = "Updated."),
        (status = 400, description = "Value does not match the declared type.", body = mrp_common::error::ProblemDetails),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[put("/system-params/{code}")]
pub async fn update_param(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<String>,
    body: web::Json<UpdateParamRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::SystemParams, Action::Configure))?;
    let code = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let existing = sp_repo::find_by_code(&mut conn, &code)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("parameter"))?;
    let v = &body.value;
    let ok = match existing.value_type.as_str() {
        "integer" => v.is_i64() || v.is_u64(),
        "decimal" => v.is_number(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "json" => true,
        _ => false,
    };
    if !ok {
        return Err(ApiError::new(
            ErrorCode::Validation,
            format!("value does not match declared type '{}'", existing.value_type),
        ));
    }
    let before_value = existing.value.clone();
    let updated = sp_repo::set_value(
        &mut conn,
        &code,
        body.value.clone(),
        Some(principal.user_id),
        Utc::now(),
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| ApiError::not_found("parameter"))?;
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "system_parameters",
            record_pk: &code,
            action: "update",
            before_data: Some(before_value),
            after_data: Some(body.value.clone()),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Ok().json(updated))
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(list_params).service(get_param).service(update_param);
}
