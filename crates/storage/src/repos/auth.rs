//! Async repository functions for the identity / RBAC tables.

use chrono::{DateTime, Utc};
use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use uuid::Uuid;

use crate::models::auth::*;
use crate::schema::{
    account_lockouts, login_attempts, refresh_tokens, role_permissions, roles, user_roles, users,
};

/// Caller MUST lowercase `name` first — the service layer normalises usernames
/// at insert time so case-sensitive `=` is sufficient and uses the unique index.
pub async fn find_user_by_username(
    conn: &mut AsyncPgConnection,
    name: &str,
) -> QueryResult<Option<User>> {
    users::table
        .filter(users::deleted_at.is_null())
        .filter(users::username.eq(name))
        .select(User::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn find_user_by_id(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<User>> {
    users::table
        .filter(users::deleted_at.is_null())
        .filter(users::id.eq(id))
        .select(User::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn insert_user(
    conn: &mut AsyncPgConnection,
    new_user: NewUser<'_>,
) -> QueryResult<User> {
    diesel::insert_into(users::table)
        .values(&new_user)
        .returning(User::as_returning())
        .get_result(conn)
        .await
}

pub async fn mark_login_success(
    conn: &mut AsyncPgConnection,
    user_id: i64,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(users::table.filter(users::id.eq(user_id)))
        .set((
            users::last_login_at.eq(at),
            users::failed_attempts.eq(0),
            users::updated_at.eq(at),
        ))
        .execute(conn)
        .await
}

pub async fn increment_failed_attempts(
    conn: &mut AsyncPgConnection,
    user_id: i64,
) -> QueryResult<i32> {
    diesel::update(users::table.filter(users::id.eq(user_id)))
        .set(users::failed_attempts.eq(users::failed_attempts + 1))
        .returning(users::failed_attempts)
        .get_result::<i32>(conn)
        .await
}

pub async fn reset_failed_attempts(
    conn: &mut AsyncPgConnection,
    user_id: i64,
) -> QueryResult<usize> {
    diesel::update(users::table.filter(users::id.eq(user_id)))
        .set(users::failed_attempts.eq(0))
        .execute(conn)
        .await
}

pub async fn insert_login_attempt(
    conn: &mut AsyncPgConnection,
    attempt: NewLoginAttempt<'_>,
) -> QueryResult<usize> {
    diesel::insert_into(login_attempts::table)
        .values(&attempt)
        .execute(conn)
        .await
}

/// Caller MUST lowercase `username` first.
pub async fn count_recent_failed_attempts(
    conn: &mut AsyncPgConnection,
    username: &str,
    since: DateTime<Utc>,
) -> QueryResult<i64> {
    login_attempts::table
        .filter(login_attempts::username_attempted.eq(username))
        .filter(login_attempts::succeeded.eq(false))
        .filter(login_attempts::attempted_at.ge(since))
        .select(count_star())
        .first::<i64>(conn)
        .await
}

pub async fn active_lockout_for(
    conn: &mut AsyncPgConnection,
    user_id: i64,
    now: DateTime<Utc>,
) -> QueryResult<Option<AccountLockout>> {
    account_lockouts::table
        .filter(account_lockouts::user_id.eq(user_id))
        .filter(account_lockouts::released_at.is_null())
        .filter(account_lockouts::unlocks_at.gt(now))
        .order(account_lockouts::locked_at.desc())
        .select(AccountLockout::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn insert_lockout(
    conn: &mut AsyncPgConnection,
    lockout: NewAccountLockout<'_>,
) -> QueryResult<AccountLockout> {
    diesel::insert_into(account_lockouts::table)
        .values(&lockout)
        .returning(AccountLockout::as_returning())
        .get_result(conn)
        .await
}

pub async fn release_lockout(
    conn: &mut AsyncPgConnection,
    user_id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        account_lockouts::table
            .filter(account_lockouts::user_id.eq(user_id))
            .filter(account_lockouts::released_at.is_null()),
    )
    .set((
        account_lockouts::released_at.eq(at),
        account_lockouts::released_by.eq(by),
    ))
    .execute(conn)
    .await
}

pub async fn insert_role(
    conn: &mut AsyncPgConnection,
    new_role: NewRole<'_>,
) -> QueryResult<Role> {
    diesel::insert_into(roles::table)
        .values(&new_role)
        .returning(Role::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_role_by_code(
    conn: &mut AsyncPgConnection,
    code: &str,
) -> QueryResult<Option<Role>> {
    roles::table
        .filter(roles::deleted_at.is_null())
        .filter(roles::code.eq(code))
        .select(Role::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_roles(conn: &mut AsyncPgConnection) -> QueryResult<Vec<Role>> {
    roles::table
        .filter(roles::deleted_at.is_null())
        .order(roles::code.asc())
        .select(Role::as_select())
        .load(conn)
        .await
}

pub async fn upsert_role_permission(
    conn: &mut AsyncPgConnection,
    grant: NewRolePermission<'_>,
) -> QueryResult<usize> {
    diesel::insert_into(role_permissions::table)
        .values(&grant)
        .on_conflict((role_permissions::role_id, role_permissions::permission))
        .do_nothing()
        .execute(conn)
        .await
}

pub async fn list_role_permissions(
    conn: &mut AsyncPgConnection,
    role_id: i64,
) -> QueryResult<Vec<String>> {
    role_permissions::table
        .filter(role_permissions::role_id.eq(role_id))
        .select(role_permissions::permission)
        .load::<String>(conn)
        .await
}

pub async fn assign_role(
    conn: &mut AsyncPgConnection,
    new_assignment: NewUserRole,
) -> QueryResult<UserRole> {
    diesel::insert_into(user_roles::table)
        .values(&new_assignment)
        .returning(UserRole::as_returning())
        .get_result(conn)
        .await
}

/// Idempotent role-grant. Returns `Ok(())` whether the row was inserted
/// or already existed. Implemented in raw SQL so the `ON CONFLICT DO
/// NOTHING` clause covers both partial-unique indexes (`plant_scope IS
/// NULL` and `plant_scope IS NOT NULL`) without poisoning the
/// surrounding transaction with a `UniqueViolation` that the seed used
/// to swallow but that left Postgres in `aborted` state.
pub async fn assign_role_idempotent(
    conn: &mut AsyncPgConnection,
    new_assignment: NewUserRole,
) -> QueryResult<()> {
    use diesel::sql_types::{BigInt, Nullable};
    diesel::sql_query(
        "INSERT INTO user_roles (user_id, role_id, plant_scope, assigned_by) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT DO NOTHING",
    )
    .bind::<BigInt, _>(new_assignment.user_id)
    .bind::<BigInt, _>(new_assignment.role_id)
    .bind::<Nullable<BigInt>, _>(new_assignment.plant_scope)
    .bind::<Nullable<BigInt>, _>(new_assignment.assigned_by)
    .execute(conn)
    .await
    .map(|_| ())
}

pub async fn user_role_codes(
    conn: &mut AsyncPgConnection,
    user_id: i64,
) -> QueryResult<Vec<String>> {
    user_roles::table
        .inner_join(roles::table.on(user_roles::role_id.eq(roles::id)))
        .filter(user_roles::user_id.eq(user_id))
        .filter(roles::deleted_at.is_null())
        .select(roles::code)
        .order(roles::code.asc())
        .load::<String>(conn)
        .await
}

pub async fn user_permissions(
    conn: &mut AsyncPgConnection,
    user_id: i64,
) -> QueryResult<Vec<String>> {
    let perms = user_roles::table
        .inner_join(role_permissions::table.on(user_roles::role_id.eq(role_permissions::role_id)))
        .filter(user_roles::user_id.eq(user_id))
        .select(role_permissions::permission)
        .load::<String>(conn)
        .await?;
    let mut unique = perms;
    unique.sort();
    unique.dedup();
    Ok(unique)
}

pub async fn insert_refresh_token(
    conn: &mut AsyncPgConnection,
    new_token: NewRefreshToken<'_>,
) -> QueryResult<RefreshTokenRow> {
    diesel::insert_into(refresh_tokens::table)
        .values(&new_token)
        .returning(RefreshTokenRow::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_refresh_by_hash(
    conn: &mut AsyncPgConnection,
    hash: &str,
) -> QueryResult<Option<RefreshTokenRow>> {
    refresh_tokens::table
        .filter(refresh_tokens::token_hash.eq(hash))
        .select(RefreshTokenRow::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn revoke_token(
    conn: &mut AsyncPgConnection,
    token_id: i64,
    reason: &str,
    replaced_by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(refresh_tokens::table.filter(refresh_tokens::id.eq(token_id)))
        .set((
            refresh_tokens::revoked_at.eq(at),
            refresh_tokens::revoke_reason.eq(reason),
            refresh_tokens::replaced_by_id.eq(replaced_by),
        ))
        .execute(conn)
        .await
}

pub async fn revoke_family(
    conn: &mut AsyncPgConnection,
    family: Uuid,
    reason: &str,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        refresh_tokens::table
            .filter(refresh_tokens::family_id.eq(family))
            .filter(refresh_tokens::revoked_at.is_null()),
    )
    .set((
        refresh_tokens::revoked_at.eq(at),
        refresh_tokens::revoke_reason.eq(reason),
    ))
    .execute(conn)
    .await
}

pub async fn list_users(
    conn: &mut AsyncPgConnection,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<User>, i64)> {
    let items = users::table
        .filter(users::deleted_at.is_null())
        .order(users::username.asc())
        .offset(offset)
        .limit(limit)
        .select(User::as_select())
        .load(conn)
        .await?;
    let total: i64 = users::table
        .filter(users::deleted_at.is_null())
        .select(count_star())
        .first(conn)
        .await?;
    Ok((items, total))
}

pub async fn soft_delete_user(
    conn: &mut AsyncPgConnection,
    user_id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(users::table.filter(users::id.eq(user_id)).filter(users::deleted_at.is_null()))
        .set((
            users::deleted_at.eq(at),
            users::is_active.eq(false),
            users::updated_at.eq(at),
            users::updated_by.eq(by),
        ))
        .execute(conn)
        .await
}
