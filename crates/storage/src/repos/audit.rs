//! Append-only audit log writer.
//!
//! Every state-changing service should emit one row. The table has a CHECK
//! constraint on `action`, so this helper hard-codes the accepted values.
//!
//! Two write paths exist:
//!
//! 1. Application-layer: handlers call [`record`] with rich context.
//! 2. Database-layer: a `BEFORE`/`AFTER` trigger writes a fallback row
//!    when application code forgets. See migration
//!    `2026-01-12-000000_data_protection`.

use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::schema::audit_log;

#[derive(Debug, Insertable)]
#[diesel(table_name = audit_log)]
pub struct NewAuditEvent<'a> {
    pub actor_user_id: Option<i64>,
    pub actor_label: Option<&'a str>,
    pub table_name: &'a str,
    pub record_pk: &'a str,
    pub action: &'a str,
    pub before_data: Option<serde_json::Value>,
    pub after_data: Option<serde_json::Value>,
    pub request_id: Option<&'a str>,
    pub ip_address: Option<&'a str>,
}

/// Best-effort audit insert. Errors are logged at warn but do not abort
/// the calling transaction — losing an audit row must not roll back the
/// business event it describes. The DB-level trigger acts as a backstop
/// even if this call is skipped.
pub async fn record(conn: &mut AsyncPgConnection, event: NewAuditEvent<'_>) {
    if let Err(e) = diesel::insert_into(audit_log::table)
        .values(&event)
        .execute(conn)
        .await
    {
        tracing::warn!(error = %e, "failed to write audit_log row");
    }
}

/// Strict audit insert: returns the underlying DB error rather than
/// swallowing it. Used by service paths whose audit obligation is
/// regulatory (e.g. user provisioning, role grants) — fail-closed in
/// those cases is the correct policy.
pub async fn record_strict(
    conn: &mut AsyncPgConnection,
    event: NewAuditEvent<'_>,
) -> QueryResult<usize> {
    diesel::insert_into(audit_log::table)
        .values(&event)
        .execute(conn)
        .await
}

/// List recent audit events emitted for a specific table/key pair.
/// Helpful for audit verification tests.
pub async fn list_for_record(
    conn: &mut AsyncPgConnection,
    table_name: &str,
    record_pk: &str,
    limit: i64,
) -> QueryResult<Vec<AuditEvent>> {
    audit_log::table
        .filter(audit_log::table_name.eq(table_name))
        .filter(audit_log::record_pk.eq(record_pk))
        .order(audit_log::occurred_at.desc())
        .limit(limit)
        .select(AuditEvent::as_select())
        .load(conn)
        .await
}

#[derive(Debug, Clone, Queryable, Selectable, serde::Serialize)]
#[diesel(table_name = audit_log)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct AuditEvent {
    pub id: i64,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    pub actor_user_id: Option<i64>,
    pub actor_label: Option<String>,
    pub table_name: String,
    pub record_pk: String,
    pub action: String,
    pub before_data: Option<serde_json::Value>,
    pub after_data: Option<serde_json::Value>,
    pub request_id: Option<String>,
    pub ip_address: Option<String>,
}
