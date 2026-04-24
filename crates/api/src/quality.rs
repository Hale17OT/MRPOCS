//! Phase 8 quality endpoints.
//!
//! Implements the ANSI Z1.4 single-sampling plan for general inspection
//! level II, with supported AQL values 0.65 / 1.0 / 2.5 / 4.0. The
//! shipped table is computed from the supplied `lot_size` at inspection
//! time so plans stay reusable across lot sizes.
//!
//! NCRs auto-generate when an item's rolling 30-day rejection rate exceeds
//! 2% (per resolution §8). Each NCR records `(plant, vendor, production_order)`
//! context for downstream action.

use actix_web::{get, post, web, HttpResponse};
use chrono::{Duration, Utc};
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_storage::models::quality::*;
use mrp_storage::repos::items as items_repo;
use mrp_storage::repos::quality as quality_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use validator::Validate;

use crate::middleware::Principal;
use crate::AppState;

const NCR_THRESHOLD_PCT: i64 = 2;
const NCR_WINDOW_DAYS: i64 = 30;

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateInspectionPlanRequest {
    #[validate(length(min = 2, max = 32))]
    pub code: String,
    #[validate(length(min = 1, max = 200))]
    pub name: String,
    pub item_id: Option<i64>,
    /// General inspection level: I, II, III. Default II.
    pub inspection_level: Option<String>,
    /// AQL — one of 0.65, 1.0, 2.5, 4.0.
    pub aql: Decimal,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateInspectionRequest {
    pub plan_id: i64,
    pub item_id: i64,
    pub lot_size: i32,
    pub plant_id: Option<i64>,
    pub vendor_id: Option<i64>,
    pub production_order_id: Option<i64>,
    pub lot_id: Option<i64>,
    pub defects: Vec<InspectionDefectRequest>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema, Clone)]
pub struct InspectionDefectRequest {
    pub defect_code_id: i64,
    pub count: i32,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InspectionResult {
    pub inspection: Inspection,
    /// `null` unless this inspection tripped the 30-day rejection-rate
    /// threshold and an NCR was auto-generated.
    pub auto_generated_ncr: Option<NonConformanceReport>,
}

#[utoipa::path(
    post, path = "/quality/inspection-plans", tag = "quality",
    security(("bearer" = [])),
    request_body = CreateInspectionPlanRequest,
    responses((status = 201, description = "Plan created.", body = InspectionPlan))
)]
#[post("/quality/inspection-plans")]
pub async fn create_plan(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateInspectionPlanRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Quality, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    let level = req.inspection_level.unwrap_or_else(|| "II".into());
    if !matches!(level.as_str(), "I" | "II" | "III") {
        return Err(ApiError::new(ErrorCode::InvalidEnum, "inspection_level must be I/II/III"));
    }
    let aql_d65 = Decimal::new(65, 2);
    let aql_d1 = Decimal::new(10, 1);
    let aql_d25 = Decimal::new(25, 1);
    let aql_d4 = Decimal::new(40, 1);
    if ![aql_d65, aql_d1, aql_d25, aql_d4].contains(&req.aql) {
        return Err(ApiError::new(
            ErrorCode::InvalidEnum,
            "aql must be one of 0.65, 1.0, 2.5, 4.0",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = quality_repo::insert_plan(
        &mut conn,
        NewInspectionPlan {
            code: &req.code,
            name: &req.name,
            item_id: req.item_id,
            inspection_level: &level,
            aql: req.aql,
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(row))
}

#[utoipa::path(
    post, path = "/quality/defect-codes", tag = "quality",
    security(("bearer" = [])),
    responses((status = 201, description = "Defect code created or updated.", body = DefectCode))
)]
#[post("/quality/defect-codes")]
pub async fn upsert_defect_code(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<UpsertDefectCodeRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Quality, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    if !matches!(req.severity.as_str(), "Critical" | "Major" | "Minor") {
        return Err(ApiError::new(ErrorCode::InvalidEnum, "severity must be Critical | Major | Minor"));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = quality_repo::upsert_defect_code(
        &mut conn,
        NewDefectCode {
            code: &req.code,
            description: &req.description,
            severity: &req.severity,
            is_active: true,
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(row))
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct UpsertDefectCodeRequest {
    #[validate(length(min = 2, max = 32))]
    pub code: String,
    #[validate(length(min = 1, max = 200))]
    pub description: String,
    pub severity: String,
}

#[utoipa::path(
    post, path = "/quality/inspections", tag = "quality",
    security(("bearer" = [])),
    request_body = CreateInspectionRequest,
    responses(
        (status = 201, description = "Inspection recorded. Auto-NCR included when rolling rejection > 2%.", body = InspectionResult),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/quality/inspections")]
pub async fn create_inspection(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateInspectionRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Quality, Action::Post))?;
    body.validate()?;
    let req = body.into_inner();
    if req.lot_size <= 0 {
        return Err(ApiError::new(ErrorCode::Validation, "lot_size must be > 0"));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;

    let plan = quality_repo::find_plan(&mut conn, req.plan_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("inspection plan"))?;
    let item = items_repo::find_item(&mut conn, req.item_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("item"))?;

    let sample_size = ansi_z14_sample_size(req.lot_size, &plan.inspection_level);
    let accept_max = ansi_z14_accept_number(sample_size, plan.aql);
    let rejected_count: i32 = req.defects.iter().map(|d| d.count).sum();
    let disposition = if rejected_count <= accept_max { "Accepted" } else { "Rejected" };

    let inspection = quality_repo::insert_inspection(
        &mut conn,
        NewInspection {
            plan_id: plan.id,
            item_id: item.id,
            plant_id: req.plant_id,
            lot_id: req.lot_id,
            vendor_id: req.vendor_id,
            production_order_id: req.production_order_id,
            lot_size: req.lot_size,
            sample_size,
            accept_max,
            rejected_count,
            disposition,
            inspected_by: Some(principal.user_id),
            notes: req.notes.as_deref().unwrap_or(""),
        },
    )
    .await
    .map_err(ApiError::from)?;

    for d in &req.defects {
        if d.count <= 0 {
            return Err(ApiError::new(ErrorCode::Validation, "defect count must be > 0"));
        }
        let _code = quality_repo::find_defect_code(&mut conn, d.defect_code_id)
            .await
            .map_err(ApiError::from)?
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::Validation,
                    format!("defect_code {} not found", d.defect_code_id),
                )
            })?;
        quality_repo::insert_inspection_defect(
            &mut conn,
            NewInspectionDefect {
                inspection_id: inspection.id,
                defect_code_id: d.defect_code_id,
                count: d.count,
                notes: "",
            },
        )
        .await
        .map_err(ApiError::from)?;
    }

    // NCR auto-generation: rolling 30-day rejection rate.
    let auto_ncr = maybe_generate_ncr(
        &mut conn,
        &inspection,
        req.plant_id,
        req.vendor_id,
        req.production_order_id,
        principal.user_id,
    )
    .await?;

    Ok(HttpResponse::Created().json(InspectionResult {
        inspection,
        auto_generated_ncr: auto_ncr,
    }))
}

#[utoipa::path(
    get, path = "/quality/ncrs", tag = "quality",
    security(("bearer" = [])),
    params(("item_id" = Option<i64>, Query, description = "Optional item filter")),
    responses((status = 200, description = "NCR list."))
)]
#[get("/quality/ncrs")]
pub async fn list_ncrs(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<NcrQuery>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Quality, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = quality_repo::list_ncrs(&mut conn, q.item_id, 0, 500)
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(rows))
}

#[derive(Debug, Deserialize)]
pub struct NcrQuery {
    pub item_id: Option<i64>,
}

async fn maybe_generate_ncr(
    conn: &mut diesel_async::AsyncPgConnection,
    inspection: &Inspection,
    plant_id: Option<i64>,
    vendor_id: Option<i64>,
    production_order_id: Option<i64>,
    user_id: i64,
) -> Result<Option<NonConformanceReport>, ApiError> {
    let now = Utc::now();
    let since = now - Duration::days(NCR_WINDOW_DAYS);
    let (sampled, rejected, rate) =
        quality_repo::item_rejection_rate(conn, inspection.item_id, since)
            .await
            .map_err(ApiError::from)?;
    if rate <= Decimal::from(NCR_THRESHOLD_PCT) || sampled == 0 {
        return Ok(None);
    }
    let detail = json!({
        "trigger_inspection_id": inspection.id,
        "sampled_units": sampled,
        "rejected_units": rejected,
        "window_days": NCR_WINDOW_DAYS,
        "threshold_pct": NCR_THRESHOLD_PCT,
    });
    let ncr = quality_repo::insert_ncr(
        conn,
        NewNonConformanceReport {
            item_id: inspection.item_id,
            plant_id,
            vendor_id,
            production_order_id,
            window_start: (now - Duration::days(NCR_WINDOW_DAYS)).date_naive(),
            window_end: now.date_naive(),
            rejection_rate_pct: rate,
            detail,
            status: "Open",
            created_by: Some(user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    // Notify the user who triggered the inspection so the quality hold is
    // visible immediately. Best-effort; NCR creation is the source of truth.
    let _ = mrp_storage::repos::notifications::insert(
        conn,
        mrp_storage::models::notifications::NewNotification {
            user_id,
            kind: "quality_hold",
            subject: &format!(
                "Quality hold: item {} rejection rate {:.2}%",
                inspection.item_id, rate
            ),
            body: &format!(
                "Auto-generated NCR {} for item {} over a {}-day window. Rejection rate {:.2}% exceeds the {}% threshold.",
                ncr.id, inspection.item_id, NCR_WINDOW_DAYS, rate, NCR_THRESHOLD_PCT
            ),
            data: serde_json::json!({
                "ncr_id": ncr.id,
                "item_id": inspection.item_id,
                "rejection_rate_pct": rate,
            }),
            severity: "error",
        },
    )
    .await;
    Ok(Some(ncr))
}

// --------------------------------------------------------------------------
// ANSI Z1.4 lookup
// --------------------------------------------------------------------------

/// Sample size by lot size for general inspection level II (single sampling).
/// Levels I and III shift the code letter by one in either direction; the
/// table below implements that shift by adjusting the index.
fn ansi_z14_sample_size(lot_size: i32, level: &str) -> i32 {
    // (code letter index, sample size)
    let table: &[(i64, i32)] = &[
        (8, 2), (15, 3), (25, 5), (50, 8), (90, 13), (150, 20), (280, 32),
        (500, 50), (1200, 80), (3200, 125), (10_000, 200), (35_000, 315),
        (150_000, 500), (500_000, 800), (i64::MAX, 1250),
    ];
    let mut idx = 0usize;
    for (i, (upper, _)) in table.iter().enumerate() {
        if (lot_size as i64) <= *upper {
            idx = i;
            break;
        }
    }
    // Level I shifts down (one smaller sample), level III shifts up (one larger).
    let shifted = match level {
        "I" => idx.saturating_sub(1),
        "III" => (idx + 1).min(table.len() - 1),
        _ => idx, // "II" or any other value defaults to II.
    };
    table[shifted].1
}

/// Accept number `Ac` for the given (sample_size, AQL).
/// Subset table covering the four supported AQLs.
fn ansi_z14_accept_number(sample_size: i32, aql: Decimal) -> i32 {
    // (sample_size, AQL_0.65, AQL_1.0, AQL_2.5, AQL_4.0)
    let table: &[(i32, i32, i32, i32, i32)] = &[
        (2, 0, 0, 0, 0),
        (3, 0, 0, 0, 0),
        (5, 0, 0, 0, 1),
        (8, 0, 0, 1, 1),
        (13, 0, 0, 1, 2),
        (20, 0, 1, 1, 3),
        (32, 1, 1, 2, 3),
        (50, 1, 1, 3, 5),
        (80, 1, 2, 5, 7),
        (125, 2, 3, 7, 10),
        (200, 3, 5, 10, 14),
        (315, 5, 7, 14, 21),
        (500, 7, 10, 21, 21),
        (800, 10, 14, 21, 21),
        (1250, 14, 21, 21, 21),
    ];
    let row = table
        .iter()
        .find(|r| r.0 == sample_size)
        .copied()
        .unwrap_or(*table.last().unwrap());
    let aql_d65 = Decimal::new(65, 2);
    let aql_d1 = Decimal::new(10, 1);
    let aql_d25 = Decimal::new(25, 1);
    let aql_d4 = Decimal::new(40, 1);
    if aql == aql_d65 {
        row.1
    } else if aql == aql_d1 {
        row.2
    } else if aql == aql_d25 {
        row.3
    } else if aql == aql_d4 {
        row.4
    } else {
        // Unreachable when create_plan validates aql, but pick the most
        // permissive value as defence-in-depth.
        row.4
    }
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(create_plan)
        .service(upsert_defect_code)
        .service(create_inspection)
        .service(list_ncrs);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_size_uses_general_level_ii() {
        assert_eq!(ansi_z14_sample_size(5, "II"), 2);
        assert_eq!(ansi_z14_sample_size(100, "II"), 20);
        assert_eq!(ansi_z14_sample_size(1000, "II"), 80);
    }

    #[test]
    fn level_iii_shifts_up() {
        assert_eq!(ansi_z14_sample_size(100, "III"), 32);
    }

    #[test]
    fn accept_number_matches_table() {
        let aql10 = Decimal::new(10, 1);
        let aql25 = Decimal::new(25, 1);
        assert_eq!(ansi_z14_accept_number(13, aql10), 0);
        assert_eq!(ansi_z14_accept_number(32, aql10), 1);
        assert_eq!(ansi_z14_accept_number(125, aql25), 7);
    }
}
