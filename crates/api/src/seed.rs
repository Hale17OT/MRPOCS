//! Idempotent system-bootstrap seed.
//!
//! Seeds the rows the application cannot function without:
//!
//! * Seven baseline roles + their permission grants (from the workspace
//!   permission grid).
//! * An initial `SystemAdmin` user (`MRP_ADMIN_USERNAME` / `MRP_ADMIN_PASSWORD`)
//!   with the `SystemAdmin` role assigned.
//!
//! No sample data — no sample plants, items, vendors, BOMs, or transactions.
//! Re-runs are no-ops once the gate row records the seed version.

use diesel::sql_types::Integer;
use diesel::OptionalExtension;
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::{AsyncConnection, RunQueryDsl};
use thiserror::Error;

use mrp_auth::{
    baseline_user_permissions, hash_password, permission_grid, Permission, RoleCode,
};
use mrp_common::config::AppConfig;
use mrp_storage::models::auth::{NewRole, NewRolePermission, NewUser, NewUserRole};
use mrp_storage::models::finance::NewGlAccount;
use mrp_storage::models::system_params::NewSystemParameter;
use mrp_storage::repos::auth as auth_repo;
use mrp_storage::repos::finance as finance_repo;
use mrp_storage::repos::system_params as sysparams_repo;
use mrp_storage::DbPool;

/// Bumped every time a new phase contributes seed rows.
///   1 = Phase 1 gate only
///   2 = Phase 2 roles + permissions + initial admin
///   3 = Phase 9 baseline GL chart of accounts
///   4 = Phase 11 default system parameters
///   5 = Demo accounts for every non-admin role
///   6 = ProductionPlanner gains items:delete so admin inherits it,
///       making the DELETE /items/{id} endpoint reachable in the grid.
pub const SEED_VERSION: i32 = 6;

/// One demo account per non-admin role so cold boot exposes every role
/// without an extra provisioning step. Credentials come from
/// `.env.example` via the environment — defaults here only kick in when
/// the variable is unset.
const DEMO_ROLE_USERS: &[(RoleCode, &str, &str)] = &[
    (RoleCode::PlantManager,        "plant_manager",        "MRP_DEMO_PLANT_MANAGER_USERNAME"),
    (RoleCode::ProductionPlanner,   "production_planner",   "MRP_DEMO_PRODUCTION_PLANNER_USERNAME"),
    (RoleCode::ProcurementOfficer,  "procurement_officer",  "MRP_DEMO_PROCUREMENT_OFFICER_USERNAME"),
    (RoleCode::InventoryController, "inventory_controller", "MRP_DEMO_INVENTORY_CONTROLLER_USERNAME"),
    (RoleCode::QualityInspector,    "quality_inspector",    "MRP_DEMO_QUALITY_INSPECTOR_USERNAME"),
    (RoleCode::FinanceAnalyst,      "finance_analyst",      "MRP_DEMO_FINANCE_ANALYST_USERNAME"),
];

#[derive(Debug, Error)]
pub enum SeedError {
    #[error("pool acquire failed: {0}")]
    Pool(String),
    #[error("seed query failed: {0}")]
    Query(String),
    #[error("seed configuration invalid: {0}")]
    Config(String),
}

impl From<diesel::result::Error> for SeedError {
    fn from(e: diesel::result::Error) -> Self {
        SeedError::Query(e.to_string())
    }
}

#[derive(diesel::QueryableByName)]
struct SeedRow {
    #[diesel(sql_type = Integer)]
    seed_version: i32,
}

pub async fn run_idempotent_seed(pool: &DbPool, config: &AppConfig) -> Result<(), SeedError> {
    let mut conn = pool.get().await.map_err(|e| SeedError::Pool(e.to_string()))?;

    let existing: Option<SeedRow> =
        diesel::sql_query("SELECT seed_version FROM seed_state WHERE id = 1")
            .get_result(&mut *conn)
            .await
            .optional()
            .map_err(|e| SeedError::Query(e.to_string()))?;

    if let Some(row) = &existing {
        if row.seed_version >= SEED_VERSION {
            tracing::info!(seed_version = row.seed_version, "seed already current; skipping");
            return Ok(());
        }
        tracing::info!(current = row.seed_version, target = SEED_VERSION, "advancing seed");
    } else {
        tracing::info!("no seed_state row found; performing first-time seed");
    }

    // Admin credentials come from the environment, not from a checked-in
    // sample. Defaults match `.env.example` so cold boot still works, but
    // production deployments override via Docker secrets.
    let _ = config; // reserved for future config-driven seed knobs (bcrypt cost is already picked up below)
    let admin_username =
        std::env::var("MRP_ADMIN_USERNAME").unwrap_or_else(|_| "admin".to_string());
    let admin_password = std::env::var("MRP_ADMIN_PASSWORD")
        .unwrap_or_else(|_| "ChangeMe!Now42".to_string());

    let admin_username = admin_username.trim().to_lowercase();
    if admin_username.len() < 3 {
        return Err(SeedError::Config(
            "MRP_ADMIN_USERNAME must be at least 3 characters".into(),
        ));
    }
    let admin_email = format!("{admin_username}@mrp.local");
    let password_hash = hash_password(&admin_password, config.bcrypt_cost)
        .map_err(|e| SeedError::Config(format!("bcrypt: {e}")))?;

    // Pre-hash the demo password outside the transaction so the closure
    // does not need to borrow `config` across the await boundary.
    let demo_password = std::env::var("MRP_DEMO_PASSWORD")
        .unwrap_or_else(|_| "Demo!Password123".to_string());
    let demo_hash = hash_password(&demo_password, config.bcrypt_cost)
        .map_err(|e| SeedError::Config(format!("bcrypt: {e}")))?;

    (&mut *conn)
        .transaction::<_, SeedError, _>(|tx| {
            let admin_username = admin_username.clone();
            let admin_email = admin_email.clone();
            let password_hash = password_hash.clone();
            let demo_hash = demo_hash.clone();
            async move {
                // 1) Seed roles and their permission grants.
                let grid = permission_grid();
                for (code, perms) in &grid {
                    let existing_role = auth_repo::find_role_by_code(tx, code.as_str())
                        .await
                        .map_err(query_err)?;
                    let role_id = match existing_role {
                        Some(r) => r.id,
                        None => auth_repo::insert_role(
                            tx,
                            NewRole {
                                code: code.as_str(),
                                name: code.display_name(),
                                description: role_description(*code),
                                is_system_managed: true,
                            },
                        )
                        .await
                        .map_err(query_err)?
                        .id,
                    };

                    // Baseline permissions every authenticated user holds
                    // are also granted at the role layer so JWT claims
                    // carry them without a separate code path.
                    let mut all: Vec<Permission> = perms.clone();
                    for p in baseline_user_permissions() {
                        if !all.contains(&p) {
                            all.push(p);
                        }
                    }
                    for p in &all {
                        let s = p.as_string();
                        auth_repo::upsert_role_permission(
                            tx,
                            NewRolePermission { role_id, permission: &s },
                        )
                        .await
                        .map_err(query_err)?;
                    }
                }

                // 2) Initial SystemAdmin user.
                let admin_role = auth_repo::find_role_by_code(tx, RoleCode::SystemAdmin.as_str())
                    .await
                    .map_err(query_err)?
                    .expect("SystemAdmin role was just inserted");

                let existing_admin =
                    auth_repo::find_user_by_username(tx, &admin_username)
                        .await
                        .map_err(query_err)?;
                let admin_id = match existing_admin {
                    Some(u) => u.id,
                    None => auth_repo::insert_user(
                        tx,
                        NewUser {
                            username: &admin_username,
                            email: &admin_email,
                            password_hash: &password_hash,
                            full_name: "System Administrator",
                            encrypted_payload: None,
                            encrypted_nonce: None,
                            key_version: None,
                            is_active: true,
                            created_by: None,
                        },
                    )
                    .await
                    .map_err(query_err)?
                    .id,
                };

                // Idempotent role assignment. Uses ON CONFLICT DO
                // NOTHING under the hood so a re-run does not poison
                // the surrounding transaction.
                auth_repo::assign_role_idempotent(
                    tx,
                    NewUserRole {
                        user_id: admin_id,
                        role_id: admin_role.id,
                        plant_scope: None,
                        assigned_by: None,
                    },
                )
                .await
                .map_err(query_err)?;

                // 2b) Demo account per non-admin role. Each one is
                //     idempotent: the row is created once, then on
                //     re-runs only the role assignment is reconciled.
                //     A single shared password (MRP_DEMO_PASSWORD)
                //     keeps the README's role matrix testable out of
                //     the box; rotate it before exposing the
                //     deployment outside local development.
                for (role_code, default_username, env_var) in DEMO_ROLE_USERS {
                    let username_raw = std::env::var(env_var)
                        .unwrap_or_else(|_| (*default_username).to_string());
                    let username = username_raw.trim().to_lowercase();
                    if username.len() < 3 {
                        return Err(SeedError::Config(format!(
                            "demo username for {} must be at least 3 characters",
                            role_code.as_str()
                        )));
                    }
                    let email = format!("{username}@mrp.local");
                    let full_name = format!("{} Demo", role_code.display_name());

                    let role = auth_repo::find_role_by_code(tx, role_code.as_str())
                        .await
                        .map_err(query_err)?
                        .expect("role row was just inserted by the loop above");

                    let existing = auth_repo::find_user_by_username(tx, &username)
                        .await
                        .map_err(query_err)?;
                    let user_id = match existing {
                        Some(u) => u.id,
                        None => auth_repo::insert_user(
                            tx,
                            NewUser {
                                username: &username,
                                email: &email,
                                password_hash: &demo_hash,
                                full_name: &full_name,
                                encrypted_payload: None,
                                encrypted_nonce: None,
                                key_version: None,
                                is_active: true,
                                created_by: None,
                            },
                        )
                        .await
                        .map_err(query_err)?
                        .id,
                    };

                    auth_repo::assign_role_idempotent(
                        tx,
                        NewUserRole {
                            user_id,
                            role_id: role.id,
                            plant_scope: None,
                            assigned_by: None,
                        },
                    )
                    .await
                    .map_err(query_err)?;
                }

                // 3) Baseline GL chart of accounts (Phase 9). Only the
                //    accounts the posting engine actually references — no
                //    sample data beyond what the engine uses.
                for (code, name, account_type, normal, desc) in BASELINE_GL_ACCOUNTS {
                    finance_repo::upsert_gl_account(
                        tx,
                        NewGlAccount {
                            code,
                            name,
                            account_type,
                            normal_balance: normal,
                            is_active: true,
                            is_system_managed: true,
                            description: desc,
                        },
                    )
                    .await
                    .map_err(query_err)?;
                }

                // 4) Default system parameters (Phase 11).
                for (code, value_type, value, description) in DEFAULT_SYSTEM_PARAMS {
                    sysparams_repo::upsert(
                        tx,
                        NewSystemParameter {
                            code,
                            description,
                            value_type,
                            value: serde_json::from_str(value).unwrap_or(serde_json::Value::Null),
                            updated_by: None,
                        },
                    )
                    .await
                    .map_err(query_err)?;
                }

                // 5) Update the gate row.
                diesel::sql_query(
                    "INSERT INTO seed_state (id, seeded_at, seed_version)
                     VALUES (1, NOW(), $1)
                     ON CONFLICT (id) DO UPDATE
                         SET seed_version = EXCLUDED.seed_version,
                             seeded_at = NOW()",
                )
                .bind::<Integer, _>(SEED_VERSION)
                .execute(tx)
                .await
                .map_err(query_err)?;

                tracing::info!(
                    seed_version = SEED_VERSION,
                    admin_username = %admin_username,
                    roles_seeded = grid.len(),
                    "seed complete"
                );
                Ok(())
            }
            .scope_boxed()
        })
        .await?;

    Ok(())
}

fn role_description(code: RoleCode) -> &'static str {
    match code {
        RoleCode::SystemAdmin => "Full administrative access. Manages users, roles, parameters, and audit data.",
        RoleCode::PlantManager => "Oversees a plant: org structure, capacity, production releases, reports.",
        RoleCode::ProductionPlanner => "Plans production: items, BOM, routing, MRP, planned orders.",
        RoleCode::ProcurementOfficer => "Manages vendors and purchase orders; performs three-way matching.",
        RoleCode::InventoryController => "Owns inventory transactions, lot/serial tracking, and cycle counting.",
        RoleCode::QualityInspector => "Executes AQL inspections and manages non-conformance records.",
        RoleCode::FinanceAnalyst => "Cost rollups, variance analysis, AR/AP, and GL voucher posting.",
    }
}

fn query_err(e: diesel::result::Error) -> SeedError {
    SeedError::Query(e.to_string())
}

/// Baseline GL accounts that the posting engine references directly. We do
/// not ship sample accounts beyond these — every entry corresponds to a
/// code path that names it explicitly.
const BASELINE_GL_ACCOUNTS: &[(&str, &str, &str, &str, &str)] = &[
    ("1100", "Inventory",           "Asset",     "Debit",
        "Raw materials and finished goods on hand."),
    ("1110", "Work in Process",     "Asset",     "Debit",
        "Materials issued to production not yet completed."),
    ("1200", "Goods Receipt / Invoice Receipt Clearing", "Clearing", "Credit",
        "Holds received-but-not-invoiced amounts until 3-way match completes."),
    ("1300", "Accounts Receivable", "Asset",     "Debit",
        "Customer balances owed."),
    ("2100", "Accounts Payable",    "Liability", "Credit",
        "Vendor balances owed."),
    ("4100", "Sales Revenue",       "Revenue",   "Credit",
        "Revenue from finished goods sales."),
    ("5100", "Cost of Goods Sold",  "COGS",      "Debit",
        "COGS at standard for finished goods shipped."),
    ("5200", "Material Variance",   "Expense",   "Debit",
        "Standard vs actual material cost variance."),
    ("5300", "Labour Absorption",   "Expense",   "Debit",
        "Direct labour absorbed into production at standard rates."),
    ("5400", "Overhead Absorption", "Expense",   "Debit",
        "Manufacturing overhead absorbed into production at standard rates."),
    ("5500", "Scrap and Yield Variance", "Expense", "Debit",
        "Scrap and yield variances against standard."),
];

/// Default system parameters (Phase 11). Each entry is
/// `(code, value_type, value_json, description)`.
const DEFAULT_SYSTEM_PARAMS: &[(&str, &str, &str, &str)] = &[
    ("order.auto_cancel_timeout_minutes", "integer", "30",
        "Minutes after which non-final orders are eligible for auto-cancellation."),
    ("inventory.cycle_count.cap_a_days", "integer", "30",
        "ABC class A items must be cycle-counted at least this often."),
    ("inventory.cycle_count.cap_b_days", "integer", "90",
        "ABC class B cycle-count interval (days)."),
    ("inventory.cycle_count.cap_c_days", "integer", "365",
        "ABC class C cycle-count interval (days)."),
    ("capacity.overallocation_threshold_pct", "decimal", "90",
        "Load percentage above which capacity is flagged as overallocated."),
    ("quality.ncr.rejection_threshold_pct", "decimal", "2",
        "Rolling 30-day rejection rate above which an NCR is auto-generated."),
    ("procurement.three_way_match.default_qty_tolerance_pct", "decimal", "0",
        "Default qty tolerance when a vendor has none overridden."),
    ("procurement.three_way_match.default_price_tolerance_pct", "decimal", "0",
        "Default price tolerance when a vendor has none overridden."),
];
