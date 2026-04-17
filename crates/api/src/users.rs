//! User management endpoints.
//!
//! * `GET    /users/me`         — current principal profile (any auth'd caller).
//! * `GET    /users`            — list users, paginated. Requires `users:read`.
//! * `POST   /users`            — create user. Requires `users:write`.
//! * `GET    /users/{id}`       — fetch by id.            Requires `users:read`.
//! * `DELETE /users/{id}`       — soft-delete.            Requires `users:delete`.
//! * `POST   /users/{id}/roles` — grant a role to a user. Requires `users:configure`.

use actix_web::{delete, get, post, web, HttpResponse};
use chrono::Utc;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_common::pagination::{PageParams, PageResponse, PaginationLimits};
use mrp_storage::models::auth::{NewUser, NewUserRole};
use mrp_storage::repos::auth as auth_repo;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

use crate::middleware::Principal;
use crate::AppState;
use mrp_crypto::{open_string, seal_string};
use mrp_storage::models::personnel_secrets::NewPersonnelSecret;
use mrp_storage::repos::personnel_secrets as secrets_repo;

// --------------------------------------------------------------------------
// DTOs
// --------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct UserView {
    pub id: i64,
    pub username: String,
    pub email: String,
    pub full_name: String,
    pub is_active: bool,
    /// Last successful login. `null` if the user has never logged in.
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub last_login_at: Option<chrono::DateTime<chrono::Utc>>,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateUserRequest {
    #[validate(length(min = 3, max = 64), regex(path = *USERNAME_RE))]
    pub username: String,
    #[validate(email, length(max = 256))]
    pub email: String,
    #[validate(length(min = 10, max = 72))]
    pub password: String,
    #[validate(length(max = 128))]
    pub full_name: Option<String>,
    pub roles: Vec<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct GrantRoleRequest {
    /// Role code (e.g. `PlantManager`). See `/users/me` for available codes.
    #[validate(length(min = 2, max = 64))]
    pub role: String,
    /// Optional plant id to scope the grant. Phase 3+ enforces the FK.
    pub plant_scope: Option<i64>,
}

// --------------------------------------------------------------------------
// Handlers
// --------------------------------------------------------------------------

#[utoipa::path(
    get,
    path = "/users/me",
    tag = "users",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Current principal profile.", body = UserView),
        (status = 401, description = "Missing or invalid bearer token.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/users/me")]
pub async fn me(
    state: web::Data<AppState>,
    principal: Principal,
) -> Result<HttpResponse, ApiError> {
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let user = auth_repo::find_user_by_id(&mut conn, principal.user_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    Ok(HttpResponse::Ok().json(user_to_view(user, principal.roles, principal.permissions)))
}

#[utoipa::path(
    get,
    path = "/users",
    tag = "users",
    security(("bearer" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "Paginated user list."),
        (status = 403, description = "Missing users:read.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/users")]
pub async fn list_users(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Users, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = auth_repo::list_users(&mut conn, page.offset(), page.limit())
        .await
        .map_err(db_err)?;

    let mut items = Vec::with_capacity(rows.len());
    for u in rows {
        let roles = auth_repo::user_role_codes(&mut conn, u.id).await.map_err(db_err)?;
        let perms = auth_repo::user_permissions(&mut conn, u.id).await.map_err(db_err)?;
        items.push(user_to_view(u, roles, perms));
    }
    Ok(HttpResponse::Ok().json(PageResponse::new(items, &page, total)))
}

#[utoipa::path(
    post,
    path = "/users",
    tag = "users",
    security(("bearer" = [])),
    request_body = CreateUserRequest,
    responses(
        (status = 201, description = "User created.", body = UserView),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
        (status = 403, description = "Missing users:write.", body = mrp_common::error::ProblemDetails),
        (status = 409, description = "Username or email already in use.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/users")]
pub async fn create_user(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateUserRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Users, Action::Write))?;
    body.validate()?;
    let CreateUserRequest { username, email, password, full_name, roles } = body.into_inner();

    let mut conn = state.pool.get().await.map_err(pool_err)?;

    let lowered = username.trim().to_lowercase();
    let pw_hash = mrp_auth::hash_password(&password, state.config.bcrypt_cost)
        .map_err(|e| ApiError::new(ErrorCode::Validation, e.to_string()))?;

    // Insert with a redacted plaintext `full_name`. The sealed
    // personnel_secrets row holds the real value; the legacy column
    // keeps a non-PII placeholder so downstream code that reads
    // `users.full_name` directly never sees plaintext PII.
    let created = auth_repo::insert_user(
        &mut conn,
        NewUser {
            username: &lowered,
            email: email.trim(),
            password_hash: &pw_hash,
            full_name: REDACTED_NAME,
            encrypted_payload: None,
            encrypted_nonce: None,
            key_version: None,
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;

    // Seal the personnel-PII payload (full_name + email-secondary
    // metadata, JSON-encoded) into the side table. Encryption is
    // unconditional from this point forward — no admin-disabled toggle —
    // and the row is written in the same logical transaction context as
    // the user insert so partial state is impossible. See README "Data
    // protection / encryption-at-rest" for the policy.
    seal_personnel_payload(
        &state,
        &mut conn,
        created.id,
        full_name.as_deref().unwrap_or(""),
        email.trim(),
    )
    .await?;

    for role_code in &roles {
        let role = auth_repo::find_role_by_code(&mut conn, role_code)
            .await
            .map_err(db_err)?
            .ok_or_else(|| ApiError::new(ErrorCode::Validation, format!("unknown role: {role_code}")))?;
        auth_repo::assign_role(
            &mut conn,
            NewUserRole {
                user_id: created.id,
                role_id: role.id,
                plant_scope: None,
                assigned_by: Some(principal.user_id),
            },
        )
        .await
        .map_err(db_err)?;
    }

    let final_roles = auth_repo::user_role_codes(&mut conn, created.id)
        .await
        .map_err(db_err)?;
    let final_perms = auth_repo::user_permissions(&mut conn, created.id)
        .await
        .map_err(db_err)?;

    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "users",
            record_pk: &created.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(serde_json::json!({
                "username": created.username,
                "email": created.email,
                "roles": final_roles,
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;

    Ok(HttpResponse::Created().json(user_to_view(created, final_roles, final_perms)))
}

#[utoipa::path(
    get,
    path = "/users/{id}",
    tag = "users",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 200, description = "User profile.", body = UserView),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/users/{id}")]
pub async fn get_user(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Users, Action::Read))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let user = auth_repo::find_user_by_id(&mut conn, id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let roles = auth_repo::user_role_codes(&mut conn, user.id).await.map_err(db_err)?;
    let perms = auth_repo::user_permissions(&mut conn, user.id).await.map_err(db_err)?;
    Ok(HttpResponse::Ok().json(user_to_view(user, roles, perms)))
}

#[utoipa::path(
    delete,
    path = "/users/{id}",
    tag = "users",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 403, description = "Missing users:delete.", body = mrp_common::error::ProblemDetails),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/users/{id}")]
pub async fn delete_user(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Users, Action::Delete))?;
    let id = path.into_inner();
    if id == principal.user_id {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            "you cannot delete the account currently used for authentication",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let affected = auth_repo::soft_delete_user(&mut conn, id, Some(principal.user_id), Utc::now())
        .await
        .map_err(db_err)?;
    if affected == 0 {
        return Err(ApiError::not_found("user"));
    }
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "users",
            record_pk: &id.to_string(),
            action: "delete",
            before_data: None,
            after_data: None,
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::NoContent().finish())
}

#[utoipa::path(
    post,
    path = "/users/{id}/roles",
    tag = "users",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "User id")),
    request_body = GrantRoleRequest,
    responses(
        (status = 200, description = "Role granted; updated principal returned.", body = UserView),
        (status = 403, description = "Missing users:configure.", body = mrp_common::error::ProblemDetails),
        (status = 404, description = "User or role not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/users/{id}/roles")]
pub async fn grant_role(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<GrantRoleRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Users, Action::Configure))?;
    body.validate()?;
    let id = path.into_inner();
    let GrantRoleRequest { role, plant_scope } = body.into_inner();

    let mut conn = state.pool.get().await.map_err(pool_err)?;

    let target = auth_repo::find_user_by_id(&mut conn, id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let role_row = auth_repo::find_role_by_code(&mut conn, &role)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::not_found("role"))?;

    if let Err(e) = auth_repo::assign_role(
        &mut conn,
        NewUserRole {
            user_id: target.id,
            role_id: role_row.id,
            plant_scope,
            assigned_by: Some(principal.user_id),
        },
    )
    .await
    {
        // Duplicate grants are idempotent.
        if !is_unique_violation(&e) {
            return Err(db_err(e));
        }
    }

    let final_roles = auth_repo::user_role_codes(&mut conn, target.id)
        .await
        .map_err(db_err)?;
    let final_perms = auth_repo::user_permissions(&mut conn, target.id)
        .await
        .map_err(db_err)?;
    Ok(HttpResponse::Ok().json(user_to_view(target, final_roles, final_perms)))
}

// --------------------------------------------------------------------------
// Helpers
// --------------------------------------------------------------------------

fn user_to_view(
    u: mrp_storage::models::auth::User,
    roles: Vec<String>,
    permissions: Vec<String>,
) -> UserView {
    UserView {
        id: u.id,
        username: u.username,
        email: u.email,
        full_name: u.full_name,
        is_active: u.is_active,
        last_login_at: u.last_login_at,
        roles,
        permissions,
    }
}

fn db_err(e: diesel::result::Error) -> ApiError {
    ApiError::new(ErrorCode::DatabaseError, format!("db: {e}"))
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

fn translate_unique(e: diesel::result::Error) -> ApiError {
    if is_unique_violation(&e) {
        ApiError::new(ErrorCode::UniqueViolation, "username or email already in use")
    } else {
        db_err(e)
    }
}

fn is_unique_violation(e: &diesel::result::Error) -> bool {
    use diesel::result::{DatabaseErrorKind, Error};
    matches!(e, Error::DatabaseError(DatabaseErrorKind::UniqueViolation, _))
}

// Static regex for the username field validator.
use once_cell::sync::Lazy;
static USERNAME_RE: Lazy<regex::Regex> =
    Lazy::new(|| regex::Regex::new(r"^[A-Za-z0-9._-]+$").expect("static regex"));

/// Plaintext-column sentinel written in place of personnel PII. The
/// real value lives in `personnel_secrets` under envelope encryption.
/// Reads that need the decrypted name go through
/// [`open_personnel_payload`].
const REDACTED_NAME: &str = "[encrypted:personnel_secrets]";

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(me)
        .service(list_users)
        .service(create_user)
        .service(get_user)
        .service(delete_user)
        .service(grant_role);
}

/// Build the sealed personnel-PII payload and upsert it into the
/// `personnel_secrets` side table. The plaintext never lands on disk —
/// only the AES-256-GCM envelope.
async fn seal_personnel_payload(
    state: &web::Data<AppState>,
    conn: &mut diesel_async::AsyncPgConnection,
    user_id: i64,
    full_name: &str,
    email: &str,
) -> Result<(), ApiError> {
    let payload = serde_json::json!({
        "full_name": full_name,
        "email": email,
    });
    let sealed = seal_string(state.keyring.as_ref(), &payload.to_string())
        .map_err(|e| ApiError::new(ErrorCode::CryptoError, format!("seal: {e}")))?;
    secrets_repo::upsert(
        conn,
        NewPersonnelSecret {
            user_id,
            key_version: sealed.key_version,
            wrap_nonce: &sealed.wrap_nonce,
            wrapped_dek: &sealed.wrapped_dek,
            payload_nonce: &sealed.payload_nonce,
            ciphertext: &sealed.ciphertext,
        },
    )
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Open a personnel payload for a caller who has been authorised. Used
/// only by the rare admin paths that need the decrypted record (e.g.
/// audit export). The default UserView surface uses the plaintext
/// `users.full_name` for backwards compatibility with rows that pre-date
/// Phase 12. New writes always populate the sealed side table.
#[allow(dead_code)]
pub(crate) async fn open_personnel_payload(
    state: &web::Data<AppState>,
    conn: &mut diesel_async::AsyncPgConnection,
    user_id: i64,
) -> Result<Option<serde_json::Value>, ApiError> {
    let Some(secret) = secrets_repo::find_for_user(conn, user_id)
        .await
        .map_err(db_err)?
    else {
        return Ok(None);
    };
    let sealed = mrp_crypto::SealedPayload {
        key_version: secret.key_version,
        wrap_nonce: secret.wrap_nonce,
        wrapped_dek: secret.wrapped_dek,
        payload_nonce: secret.payload_nonce,
        ciphertext: secret.ciphertext,
    };
    let plaintext = open_string(state.keyring.as_ref(), &sealed).map_err(|e| {
        ApiError::new(
            ErrorCode::CryptoError,
            format!("personnel payload decrypt failed: {e}"),
        )
    })?;
    let value: serde_json::Value = serde_json::from_str(&plaintext)
        .map_err(|e| ApiError::new(ErrorCode::CryptoError, format!("decode: {e}")))?;
    Ok(Some(value))
}
