//! User, role, permission, refresh-token, login-attempt, lockout models.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = users)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct User {
    pub id: i64,
    pub username: String,
    pub email: String,
    /// Bcrypt hash. Never serialised. Handlers must build a sanitised
    /// view struct rather than returning the raw `User` to avoid
    /// accidentally exposing the hash.
    #[serde(skip)]
    pub password_hash: String,
    pub full_name: String,
    /// AES-256-GCM ciphertext of PII payload. Never serialised raw.
    #[serde(skip)]
    pub encrypted_payload: Option<Vec<u8>>,
    #[serde(skip)]
    pub encrypted_nonce: Option<Vec<u8>>,
    pub key_version: Option<i32>,
    pub is_active: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    pub failed_attempts: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = users)]
pub struct NewUser<'a> {
    pub username: &'a str,
    pub email: &'a str,
    pub password_hash: &'a str,
    pub full_name: &'a str,
    pub encrypted_payload: Option<&'a [u8]>,
    pub encrypted_nonce: Option<&'a [u8]>,
    pub key_version: Option<i32>,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, Deserialize)]
#[diesel(table_name = roles)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Role {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub is_system_managed: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = roles)]
pub struct NewRole<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub is_system_managed: bool,
}

#[derive(Debug, Clone, Queryable, Insertable, Selectable)]
#[diesel(table_name = role_permissions)]
pub struct RolePermission {
    pub role_id: i64,
    pub permission: String,
    pub granted_at: DateTime<Utc>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = role_permissions)]
pub struct NewRolePermission<'a> {
    pub role_id: i64,
    pub permission: &'a str,
}

#[derive(Debug, Clone, Queryable, Identifiable, Selectable)]
#[diesel(table_name = user_roles)]
pub struct UserRole {
    pub id: i64,
    pub user_id: i64,
    pub role_id: i64,
    pub plant_scope: Option<i64>,
    pub assigned_at: DateTime<Utc>,
    pub assigned_by: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = user_roles)]
pub struct NewUserRole {
    pub user_id: i64,
    pub role_id: i64,
    pub plant_scope: Option<i64>,
    pub assigned_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Identifiable, Selectable)]
#[diesel(table_name = refresh_tokens)]
pub struct RefreshTokenRow {
    pub id: i64,
    pub family_id: Uuid,
    pub user_id: i64,
    pub token_hash: String,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoke_reason: Option<String>,
    pub replaced_by_id: Option<i64>,
    pub user_agent: Option<String>,
    pub ip_address: Option<String>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = refresh_tokens)]
pub struct NewRefreshToken<'a> {
    pub family_id: Uuid,
    pub user_id: i64,
    pub token_hash: &'a str,
    pub expires_at: DateTime<Utc>,
    pub user_agent: Option<&'a str>,
    pub ip_address: Option<String>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = login_attempts)]
pub struct NewLoginAttempt<'a> {
    pub username_attempted: &'a str,
    pub user_id: Option<i64>,
    pub succeeded: bool,
    pub ip_address: Option<String>,
    pub user_agent: Option<&'a str>,
    pub failure_reason: Option<&'a str>,
}

#[derive(Debug, Clone, Queryable, Identifiable, Selectable)]
#[diesel(table_name = account_lockouts)]
pub struct AccountLockout {
    pub id: i64,
    pub user_id: i64,
    pub locked_at: DateTime<Utc>,
    pub unlocks_at: DateTime<Utc>,
    pub released_at: Option<DateTime<Utc>>,
    pub released_by: Option<i64>,
    pub reason: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = account_lockouts)]
pub struct NewAccountLockout<'a> {
    pub user_id: i64,
    pub unlocks_at: DateTime<Utc>,
    pub reason: &'a str,
}
