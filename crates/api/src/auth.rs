//! Authentication endpoints + login/refresh service logic.
//!
//! Endpoints:
//!
//! * `POST /auth/login`    — username + password → access + refresh tokens.
//! * `POST /auth/refresh`  — single-use refresh-token rotation; reuse of a
//!                            revoked refresh token revokes the entire family.
//! * `POST /auth/logout`   — revoke the supplied refresh token (and its family).
//! * `GET  /users/me`      — current principal profile (see `users.rs`).

use actix_web::{post, web, HttpRequest, HttpResponse};
use chrono::{Duration, Utc};
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::AsyncConnection;
use mrp_auth::{
    hash_token, issue_access_token, issue_refresh_token, verify_password, verify_refresh_token,
    JwtError, RefreshIssue,
};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_storage::models::auth::{
    NewAccountLockout, NewLoginAttempt, NewRefreshToken,
};
use mrp_storage::repos::audit as audit_repo;
use mrp_storage::repos::auth as auth_repo;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;
use validator::Validate;

use crate::middleware::Principal;
use crate::AppState;

// --------------------------------------------------------------------------
// Request / response DTOs
// --------------------------------------------------------------------------

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct LoginRequest {
    /// Username (case-insensitive). 3-64 characters.
    #[validate(length(min = 3, max = 64))]
    pub username: String,
    /// Password in plaintext. Never logged.
    #[validate(length(min = 1, max = 72))]
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TokenPair {
    /// Bearer access token (HS256 JWT). TTL is the configured access TTL.
    pub access_token: String,
    /// Refresh token. Single-use; rotated on every `/auth/refresh` call.
    pub refresh_token: String,
    /// Lifetime of the access token in seconds.
    pub access_token_expires_in: i64,
    /// Lifetime of the refresh token in seconds.
    pub refresh_token_expires_in: i64,
    pub token_type: &'static str,
    pub user_id: i64,
    pub roles: Vec<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct RefreshRequest {
    #[validate(length(min = 16))]
    pub refresh_token: String,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct LogoutRequest {
    #[validate(length(min = 16))]
    pub refresh_token: String,
}

// --------------------------------------------------------------------------
// Handlers
// --------------------------------------------------------------------------

#[utoipa::path(
    post,
    path = "/auth/login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Tokens issued.", body = TokenPair),
        (status = 401, description = "Invalid credentials, locked, or disabled.", body = mrp_common::error::ProblemDetails),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/auth/login")]
pub async fn login(
    req: HttpRequest,
    state: web::Data<AppState>,
    body: web::Json<LoginRequest>,
) -> Result<HttpResponse, ApiError> {
    body.validate()?;
    let LoginRequest { username, password } = body.into_inner();
    let lowered = username.trim().to_lowercase();
    let now = Utc::now();

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let client_meta = ClientMeta::from_request(&req);

    let outcome = perform_login(
        &state,
        &mut conn,
        &lowered,
        &password,
        now,
        client_meta.clone(),
    )
    .await?;

    Ok(HttpResponse::Ok().json(outcome))
}

#[utoipa::path(
    post,
    path = "/auth/refresh",
    tag = "auth",
    request_body = RefreshRequest,
    responses(
        (status = 200, description = "New token pair issued; supplied refresh token revoked.", body = TokenPair),
        (status = 401, description = "Refresh token unknown, expired, or reused.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/auth/refresh")]
pub async fn refresh(
    req: HttpRequest,
    state: web::Data<AppState>,
    body: web::Json<RefreshRequest>,
) -> Result<HttpResponse, ApiError> {
    body.validate()?;
    let RefreshRequest { refresh_token } = body.into_inner();
    let now = Utc::now();

    let claims = verify_refresh_token(&state.jwt, &refresh_token).map_err(|e| match e {
        JwtError::Expired => ApiError::new(ErrorCode::TokenExpired, "refresh token expired"),
        _ => ApiError::new(ErrorCode::Unauthorized, "refresh token rejected"),
    })?;
    let token_hash = hash_token(&refresh_token);
    let family_id = Uuid::parse_str(&claims.family_id)
        .map_err(|_| ApiError::new(ErrorCode::Unauthorized, "refresh token malformed"))?;

    // Hoist out of `state` so the transaction closure can capture the few
    // values it needs without borrow conflict with `state.pool`.
    let jwt = state.jwt.clone();
    let access_ttl_secs = jwt.access_ttl.num_seconds();
    let refresh_ttl_secs = jwt.refresh_ttl.num_seconds();
    let client_meta = ClientMeta::from_request(&req);
    let mut conn = state.pool.get().await.map_err(pool_err)?;

    let result = (&mut *conn)
        .transaction::<_, ApiError, _>(|tx| {
            let token_hash = token_hash.clone();
            let client_meta = client_meta.clone();
            let jwt = jwt.clone();
            async move {
                let row = auth_repo::find_refresh_by_hash(tx, &token_hash)
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| {
                        ApiError::new(ErrorCode::Unauthorized, "refresh token unknown")
                    })?;

                if row.revoked_at.is_some() {
                    // Reuse of a revoked token: revoke the entire family.
                    auth_repo::revoke_family(tx, family_id, "refresh-reused", now)
                        .await
                        .map_err(db_err)?;
                    return Err(ApiError::new(
                        ErrorCode::TokenReused,
                        "refresh token already used; family revoked",
                    ));
                }
                if row.expires_at <= now {
                    return Err(ApiError::new(ErrorCode::TokenExpired, "refresh token expired"));
                }

                let user = auth_repo::find_user_by_id(tx, row.user_id)
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| {
                        ApiError::new(ErrorCode::Unauthorized, "user no longer exists")
                    })?;
                if !user.is_active || user.deleted_at.is_some() {
                    auth_repo::revoke_family(tx, family_id, "user-disabled", now)
                        .await
                        .map_err(db_err)?;
                    return Err(ApiError::new(ErrorCode::Unauthorized, "account disabled"));
                }

                let roles = auth_repo::user_role_codes(tx, user.id).await.map_err(db_err)?;
                let perms = auth_repo::user_permissions(tx, user.id).await.map_err(db_err)?;

                let access = issue_access_token(&jwt, user.id, &roles, &perms)
                    .map_err(|e| ApiError::internal(format!("access issue: {e}")))?;

                let new_refresh: RefreshIssue = issue_refresh_token(&jwt, user.id, family_id)
                    .map_err(|e| ApiError::internal(format!("refresh issue: {e}")))?;

                let inserted = auth_repo::insert_refresh_token(
                    tx,
                    NewRefreshToken {
                        family_id,
                        user_id: user.id,
                        token_hash: &new_refresh.token_hash,
                        expires_at: new_refresh.expires_at,
                        user_agent: client_meta.user_agent.as_deref(),
                        ip_address: client_meta.ip.clone(),
                    },
                )
                .await
                .map_err(db_err)?;

                auth_repo::revoke_token(tx, row.id, "rotated", Some(inserted.id), now)
                    .await
                    .map_err(db_err)?;

                Ok(TokenPair {
                    access_token: access,
                    refresh_token: new_refresh.token,
                    access_token_expires_in: access_ttl_secs,
                    refresh_token_expires_in: refresh_ttl_secs,
                    token_type: "Bearer",
                    user_id: user.id,
                    roles,
                })
            }
            .scope_boxed()
        })
        .await?;

    Ok(HttpResponse::Ok().json(result))
}

#[utoipa::path(
    post,
    path = "/auth/logout",
    tag = "auth",
    request_body = LogoutRequest,
    responses(
        (status = 204, description = "Token (and its family) revoked. Idempotent — unknown tokens also return 204."),
    )
)]
#[post("/auth/logout")]
pub async fn logout(
    state: web::Data<AppState>,
    body: web::Json<LogoutRequest>,
) -> Result<HttpResponse, ApiError> {
    body.validate()?;
    let LogoutRequest { refresh_token } = body.into_inner();
    let now = Utc::now();

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let token_hash = hash_token(&refresh_token);

    if let Some(row) = auth_repo::find_refresh_by_hash(&mut conn, &token_hash)
        .await
        .map_err(db_err)?
    {
        auth_repo::revoke_family(&mut conn, row.family_id, "logout", now)
            .await
            .map_err(db_err)?;
        audit_repo::record(
            &mut conn,
            mrp_storage::repos::audit::NewAuditEvent {
                actor_user_id: Some(row.user_id),
                actor_label: None,
                table_name: "refresh_tokens",
                record_pk: &row.family_id.to_string(),
                action: "logout",
                before_data: None,
                after_data: None,
                request_id: None,
                ip_address: None,
            },
        )
        .await;
    }
    // Always 204 to avoid token-enumeration via response shape.
    Ok(HttpResponse::NoContent().finish())
}

// --------------------------------------------------------------------------
// Login orchestration (extracted for testability)
// --------------------------------------------------------------------------

async fn perform_login(
    state: &AppState,
    conn: &mut diesel_async::AsyncPgConnection,
    lowered_username: &str,
    plaintext_password: &str,
    now: chrono::DateTime<Utc>,
    client_meta: ClientMeta,
) -> Result<TokenPair, ApiError> {
    let max_attempts = state.config.max_login_attempts as i64;
    let lockout_window = Duration::seconds(state.config.lockout_duration_seconds as i64);

    let user = auth_repo::find_user_by_username(conn, lowered_username)
        .await
        .map_err(db_err)?;

    // Audit the attempt up-front regardless of outcome.
    let user_id = user.as_ref().map(|u| u.id);

    // Lock check.
    if let Some(u) = user.as_ref() {
        if let Some(lock) = auth_repo::active_lockout_for(conn, u.id, now)
            .await
            .map_err(db_err)?
        {
            record_attempt(
                conn,
                lowered_username,
                user_id,
                false,
                Some("account_locked"),
                &client_meta,
            )
            .await?;
            return Err(ApiError::new(
                ErrorCode::AccountLocked,
                format!(
                    "account locked until {}",
                    mrp_common::datetime::render_datetime(lock.unlocks_at)
                ),
            ));
        }
    }

    let user = match user {
        Some(u) if u.is_active && u.deleted_at.is_none() => u,
        Some(_) => {
            record_attempt(
                conn,
                lowered_username,
                user_id,
                false,
                Some("disabled"),
                &client_meta,
            )
            .await?;
            return Err(invalid_credentials());
        }
        None => {
            record_attempt(
                conn,
                lowered_username,
                None,
                false,
                Some("unknown_user"),
                &client_meta,
            )
            .await?;
            // Sleep briefly to flatten timing differences between known/unknown users.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            return Err(invalid_credentials());
        }
    };

    let password_ok = verify_password(plaintext_password, &user.password_hash)
        .map_err(|e| ApiError::internal(format!("bcrypt: {e}")))?;
    if !password_ok {
        record_attempt(
            conn,
            lowered_username,
            Some(user.id),
            false,
            Some("bad_password"),
            &client_meta,
        )
        .await?;
        audit_repo::record(
            conn,
            mrp_storage::repos::audit::NewAuditEvent {
                actor_user_id: Some(user.id),
                actor_label: Some(&user.username),
                table_name: "users",
                record_pk: &user.id.to_string(),
                action: "failed_login",
                before_data: None,
                after_data: None,
                request_id: None,
                ip_address: client_meta.ip.as_deref(),
            },
        )
        .await;
        auth_repo::increment_failed_attempts(conn, user.id)
            .await
            .map_err(db_err)?;

        let since = now - lockout_window;
        let recent_failures = auth_repo::count_recent_failed_attempts(conn, lowered_username, since)
            .await
            .map_err(db_err)?;
        if recent_failures >= max_attempts {
            let unlocks_at = now + lockout_window;
            auth_repo::insert_lockout(
                conn,
                NewAccountLockout {
                    user_id: user.id,
                    unlocks_at,
                    reason: "failed_login_threshold",
                },
            )
            .await
            .map_err(db_err)?;
            audit_repo::record(
                conn,
                mrp_storage::repos::audit::NewAuditEvent {
                    actor_user_id: Some(user.id),
                    actor_label: Some(&user.username),
                    table_name: "users",
                    record_pk: &user.id.to_string(),
                    action: "lockout",
                    before_data: None,
                    after_data: Some(serde_json::json!({"unlocks_at": unlocks_at.to_rfc3339()})),
                    request_id: None,
                    ip_address: client_meta.ip.as_deref(),
                },
            )
            .await;
            return Err(ApiError::new(
                ErrorCode::AccountLocked,
                format!(
                    "account locked until {}",
                    mrp_common::datetime::render_datetime(unlocks_at)
                ),
            ));
        }
        return Err(invalid_credentials());
    }

    record_attempt(conn, lowered_username, Some(user.id), true, None, &client_meta).await?;
    auth_repo::mark_login_success(conn, user.id, now)
        .await
        .map_err(db_err)?;
    auth_repo::reset_failed_attempts(conn, user.id)
        .await
        .map_err(db_err)?;
    auth_repo::release_lockout(conn, user.id, None, now)
        .await
        .map_err(db_err)?;
    audit_repo::record(
        conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(user.id),
            actor_label: Some(&user.username),
            table_name: "users",
            record_pk: &user.id.to_string(),
            action: "login",
            before_data: None,
            after_data: None,
            request_id: None,
            ip_address: client_meta.ip.as_deref(),
        },
    )
    .await;

    let roles = auth_repo::user_role_codes(conn, user.id).await.map_err(db_err)?;
    let perms = auth_repo::user_permissions(conn, user.id).await.map_err(db_err)?;

    let access = issue_access_token(&state.jwt, user.id, &roles, &perms)
        .map_err(|e| ApiError::internal(format!("access issue: {e}")))?;
    let family_id = Uuid::new_v4();
    let refresh_issue = issue_refresh_token(&state.jwt, user.id, family_id)
        .map_err(|e| ApiError::internal(format!("refresh issue: {e}")))?;

    auth_repo::insert_refresh_token(
        conn,
        NewRefreshToken {
            family_id,
            user_id: user.id,
            token_hash: &refresh_issue.token_hash,
            expires_at: refresh_issue.expires_at,
            user_agent: client_meta.user_agent.as_deref(),
            ip_address: client_meta.ip.clone(),
        },
    )
    .await
    .map_err(db_err)?;

    Ok(TokenPair {
        access_token: access,
        refresh_token: refresh_issue.token,
        access_token_expires_in: state.jwt.access_ttl.num_seconds(),
        refresh_token_expires_in: state.jwt.refresh_ttl.num_seconds(),
        token_type: "Bearer",
        user_id: user.id,
        roles,
    })
}

async fn record_attempt(
    conn: &mut diesel_async::AsyncPgConnection,
    username: &str,
    user_id: Option<i64>,
    succeeded: bool,
    failure_reason: Option<&str>,
    meta: &ClientMeta,
) -> Result<(), ApiError> {
    auth_repo::insert_login_attempt(
        conn,
        NewLoginAttempt {
            username_attempted: username,
            user_id,
            succeeded,
            ip_address: meta.ip.clone(),
            user_agent: meta.user_agent.as_deref(),
            failure_reason,
        },
    )
    .await
    .map_err(db_err)?;
    Ok(())
}

#[derive(Clone, Default)]
struct ClientMeta {
    ip: Option<String>,
    user_agent: Option<String>,
}

impl ClientMeta {
    fn from_request(req: &HttpRequest) -> Self {
        let ip = req
            .peer_addr()
            .map(|s| s.ip().to_string())
            .or_else(|| {
                req.headers()
                    .get("x-forwarded-for")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.split(',').next())
                    .map(|s| s.trim().to_string())
            });
        let user_agent = req
            .headers()
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.chars().take(255).collect::<String>());
        Self { ip, user_agent }
    }
}

fn invalid_credentials() -> ApiError {
    ApiError::new(ErrorCode::InvalidCredentials, "invalid username or password")
}

fn db_err(e: diesel::result::Error) -> ApiError {
    ApiError::new(ErrorCode::DatabaseError, format!("db: {e}"))
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(login).service(refresh).service(logout);
}

// --------------------------------------------------------------------------
// Tests
// --------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use mrp_common::error::ErrorCode;

    #[test]
    fn validation_rejects_short_username() {
        let body = LoginRequest { username: "ab".into(), password: "long-enough-pw".into() };
        let err = body.validate().unwrap_err();
        let api: ApiError = err.into();
        assert_eq!(api.code, ErrorCode::Validation);
    }

    #[test]
    fn validation_rejects_empty_password() {
        let body = LoginRequest { username: "validuser".into(), password: String::new() };
        let err = body.validate().unwrap_err();
        let api: ApiError = err.into();
        assert_eq!(api.code, ErrorCode::Validation);
    }
}
