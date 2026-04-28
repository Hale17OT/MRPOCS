//! In-process scheduled maintenance tasks.
//!
//! Single-process deployment design: the API container runs the same
//! Actix server plus a tokio background task that performs periodic
//! maintenance work. The work currently consists of the production-order
//! auto-cancel sweep; future maintenance jobs can plug into the same
//! ticker.
//!
//! ## Cadence
//!
//! Controlled by `AppConfig::auto_cancel_interval_seconds`. Default 300
//! (5 minutes). Setting to 0 disables the background task — the
//! `/system/orders/auto-cancel` endpoint remains callable for manual
//! invocation.
//!
//! ## Failure semantics
//!
//! The task logs and continues on every error. A failed sweep iteration
//! never crashes the server; the next tick retries. Each sweep emits an
//! `audit_log` row per cancellation via the same code path the manual
//! endpoint uses, so observability is unchanged.

use chrono::Utc;
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use mrp_storage::DbPool;
use std::time::Duration as StdDuration;

/// Cancellation reason written to `production_orders.cancel_reason`
/// when the in-process scheduler fires.
const REASON_PREFIX: &str = "auto-cancelled by background scheduler after";

/// Spawn the background scheduler. Returns immediately; the spawned
/// tokio task lives for the process lifetime.
pub fn spawn_auto_cancel(pool: DbPool, interval_seconds: u64) {
    if interval_seconds == 0 {
        tracing::info!("auto-cancel scheduler disabled (interval_seconds = 0)");
        return;
    }
    tracing::info!(
        interval_seconds,
        "spawning in-process auto-cancel scheduler"
    );
    actix_rt::spawn(async move {
        let mut ticker = tokio::time::interval(StdDuration::from_secs(interval_seconds));
        // First tick fires immediately by default; skip it so the first
        // sweep waits one interval after boot. This avoids a thundering
        // sweep on cold start while the API is still warming the pool.
        ticker.tick().await;
        loop {
            ticker.tick().await;
            if let Err(e) = run_sweep_iteration(&pool).await {
                tracing::warn!(error = %e, "auto-cancel scheduler iteration failed");
            }
        }
    });
}

async fn run_sweep_iteration(pool: &DbPool) -> Result<(), String> {
    let mut conn = pool.get().await.map_err(|e| format!("pool: {e}"))?;
    let timeout_minutes = read_timeout_minutes(&mut conn).await.unwrap_or(30);
    if timeout_minutes <= 0 {
        return Ok(());
    }
    let cutoff = Utc::now() - chrono::Duration::minutes(timeout_minutes);

    use mrp_storage::schema::production_orders;
    let stale: Vec<i64> = production_orders::table
        .filter(production_orders::status.eq_any(["Planned", "PendingApproval"]))
        .filter(production_orders::cancelled_at.is_null())
        .filter(production_orders::created_at.lt(cutoff))
        .select(production_orders::id)
        .load::<i64>(&mut conn)
        .await
        .map_err(|e| format!("scan: {e}"))?;

    if stale.is_empty() {
        return Ok(());
    }

    let now = Utc::now();
    let reason = format!(
        "{REASON_PREFIX} {timeout_minutes} minutes idle in non-final status"
    );
    let mut cancelled = 0usize;
    for id in &stale {
        let affected = diesel::update(
            production_orders::table
                .filter(production_orders::id.eq(*id))
                .filter(production_orders::cancelled_at.is_null())
                .filter(production_orders::status.eq_any(["Planned", "PendingApproval"])),
        )
        .set((
            production_orders::status.eq("Cancelled"),
            production_orders::cancelled_at.eq(now),
            production_orders::cancel_reason.eq(reason.clone()),
            production_orders::updated_at.eq(now),
            production_orders::closed_at.eq(now),
        ))
        .execute(&mut conn)
        .await
        .map_err(|e| format!("update: {e}"))?;
        if affected > 0 {
            cancelled += 1;
            mrp_storage::repos::audit::record(
                &mut conn,
                mrp_storage::repos::audit::NewAuditEvent {
                    actor_user_id: None,
                    actor_label: Some("system.scheduler.auto_cancel"),
                    table_name: "production_orders",
                    record_pk: &id.to_string(),
                    action: "cancel",
                    before_data: None,
                    after_data: Some(serde_json::json!({
                        "reason": reason,
                        "timeout_minutes": timeout_minutes,
                    })),
                    request_id: None,
                    ip_address: None,
                },
            )
            .await;
        }
    }
    tracing::info!(
        cancelled,
        matched = stale.len(),
        timeout_minutes,
        "scheduler auto-cancel sweep complete"
    );
    Ok(())
}

async fn read_timeout_minutes(
    conn: &mut diesel_async::AsyncPgConnection,
) -> Result<i64, String> {
    let row = mrp_storage::repos::system_params::find_by_code(
        conn,
        "order.auto_cancel_timeout_minutes",
    )
    .await
    .map_err(|e| format!("system_params lookup: {e}"))?;
    Ok(row.and_then(|p| p.value.as_i64()).unwrap_or(30))
}
