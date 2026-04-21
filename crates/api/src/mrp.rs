//! MRP run orchestration.
//!
//! `POST /mrp/runs` triggers a synchronous MRP run for the requested plant
//! and demand inputs. The handler:
//!
//! 1. Inserts an `mrp_runs` row (status = Running).
//! 2. Persists every top-level demand row.
//! 3. Loads item snapshots (on-hand, lead time, safety stock, lot sizing,
//!    active BOM components) into memory.
//! 4. Calls the pure [`mrp_engine::run_mrp`] function.
//! 5. Writes `mrp_results`, `mrp_exceptions`, planned orders/requisitions,
//!    and the dependent-demand rows back to the database.
//! 6. Marks the run `Completed`.

use actix_web::{get, post, web, HttpResponse};
use chrono::{NaiveDate, Utc};
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::AsyncConnection;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_engine::{
    BomComponentSnapshot, DemandInput, ItemSnapshot, LotSizing, MrpRunOutput, SourceKind,
};
use mrp_storage::models::mrp::*;
use mrp_storage::repos::inventory as inv_repo;
use mrp_storage::repos::items as items_repo;
use mrp_storage::repos::mrp as mrp_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use utoipa::ToSchema;
use validator::Validate;

use crate::middleware::Principal;
use crate::AppState;

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct MrpRunRequest {
    pub plant_id: i64,
    #[validate(range(min = 1, max = 365))]
    pub horizon_days: i32,
    pub demands: Vec<MrpDemandRequest>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema, Clone)]
pub struct MrpDemandRequest {
    pub item_id: i64,
    pub quantity: Decimal,
    #[serde(with = "mrp_common::datetime::date")]
    pub due_date: NaiveDate,
    #[validate(length(max = 64))]
    pub source: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MrpRunResponse {
    pub run_id: i64,
    pub plant_id: i64,
    pub status: String,
    pub sku_count: i32,
    pub exception_count: i32,
    pub planned_order_count: i32,
    pub planned_production_orders: Vec<PlannedProductionOrder>,
    pub planned_purchase_requisitions: Vec<PlannedPurchaseRequisition>,
    pub exceptions: Vec<MrpException>,
}

#[utoipa::path(
    post, path = "/mrp/runs", tag = "mrp",
    security(("bearer" = [])),
    request_body = MrpRunRequest,
    responses(
        (status = 200, description = "MRP run completed.", body = MrpRunResponse),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
        (status = 403, description = "Missing mrp:execute.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/mrp/runs")]
pub async fn create_run(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<MrpRunRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Mrp, Action::Execute))?;
    body.validate()?;
    let req = body.into_inner();
    if req.demands.is_empty() {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "demands must contain at least one item",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let user_id = principal.user_id;
    let now = Utc::now();
    let today = now.date_naive();

    let result = (&mut *conn)
        .transaction::<_, ApiError, _>(|tx| {
            let req = req.clone_for_tx();
            async move {
                let run = mrp_repo::insert_run(
                    tx,
                    NewMrpRun {
                        plant_id: req.plant_id,
                        horizon_days: req.horizon_days,
                        initiated_by: user_id,
                        status: "Running",
                        notes: req.notes.as_deref().unwrap_or(""),
                    },
                )
                .await
                .map_err(ApiError::from)?;

                // Persist top-level demands and collect their item_ids.
                let mut demand_inputs = Vec::with_capacity(req.demands.len());
                let mut all_items: std::collections::HashSet<i64> = Default::default();
                for d in &req.demands {
                    let row = mrp_repo::insert_demand(
                        tx,
                        NewMrpDemandInput {
                            run_id: run.id,
                            item_id: d.item_id,
                            quantity: d.quantity,
                            due_date: d.due_date,
                            source: d.source.as_deref().unwrap_or("manual"),
                            parent_demand_id: None,
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                    demand_inputs.push((row.id, DemandInput {
                        item_id: d.item_id,
                        quantity: d.quantity,
                        due_date: d.due_date,
                        parent_index: None,
                    }));
                    all_items.insert(d.item_id);
                }

                // Build a snapshot graph by walking BOM components from each
                // top-level demand. The engine itself walks the graph; we
                // pre-load every reachable item to avoid round-trips inside
                // the engine.
                let mut snapshots: HashMap<i64, ItemSnapshot> = HashMap::new();
                let mut to_visit: Vec<i64> = all_items.into_iter().collect();
                while let Some(item_id) = to_visit.pop() {
                    if snapshots.contains_key(&item_id) {
                        continue;
                    }
                    let item = items_repo::find_item(tx, item_id)
                        .await
                        .map_err(ApiError::from)?
                        .ok_or_else(|| {
                            ApiError::new(ErrorCode::Validation, format!("item {item_id} not found"))
                        })?;

                    // On-hand: sum of Available balances across warehouses.
                    let (balances, _) = inv_repo::list_balances(tx, Some(item.id), None, 0, 500)
                        .await
                        .map_err(ApiError::from)?;
                    let on_hand: Decimal = balances
                        .iter()
                        .filter(|b| b.status == "Available")
                        .map(|b| b.quantity)
                        .sum();

                    let kind = if item.kind == "FinishedGood" || item.kind == "Component" {
                        SourceKind::Produce
                    } else {
                        SourceKind::Purchase
                    };

                    let (components, bom_missing) = if kind == SourceKind::Produce {
                        match find_active_bom_components(tx, item.id).await? {
                            Some(comps) => (comps, false),
                            None => (vec![], true),
                        }
                    } else {
                        (vec![], false)
                    };

                    let routing_missing = kind == SourceKind::Produce
                        && find_active_routing_present(tx, item.id).await? == false;

                    for c in &components {
                        to_visit.push(c.child_item_id);
                    }

                    let lot_sizing = match item.lot_sizing.as_str() {
                        "LFL" => LotSizing::LotForLot,
                        "FOQ" => LotSizing::FixedOrderQty(
                            item.fixed_order_qty.unwrap_or(Decimal::ONE),
                        ),
                        "EOQ" => {
                            // Annualised demand drives sqrt(2DS/H). We
                            // derive it from the gross demand for this
                            // item in the request, extrapolated to a year
                            // by the run horizon. Falls back to 1 when no
                            // demand information is available.
                            let item_demand: Decimal = req
                                .demands
                                .iter()
                                .filter(|d| d.item_id == item.id)
                                .map(|d| d.quantity)
                                .sum();
                            let horizon = Decimal::from(req.horizon_days.max(1));
                            let annual = if item_demand > Decimal::ZERO {
                                ((item_demand * Decimal::from(365)) / horizon).max(Decimal::ONE)
                            } else {
                                Decimal::ONE
                            };
                            LotSizing::EconomicOrderQty {
                                annual_demand: annual,
                                ordering_cost: item
                                    .eoq_ordering_cost
                                    .unwrap_or(Decimal::ONE),
                                holding_cost: item.eoq_holding_cost.unwrap_or(Decimal::ONE),
                            }
                        }
                        other => {
                            return Err(ApiError::new(
                                ErrorCode::Internal,
                                format!("unknown lot_sizing '{other}'"),
                            ))
                        }
                    };

                    snapshots.insert(
                        item.id,
                        ItemSnapshot {
                            item_id: item.id,
                            kind,
                            lead_time_days: item.lead_time_days,
                            safety_stock: item.safety_stock,
                            on_hand,
                            lot_sizing,
                            components,
                            bom_missing,
                            routing_missing,
                        },
                    );
                }

                // Run the engine.
                let demand_only: Vec<DemandInput> = demand_inputs
                    .iter()
                    .map(|(_, d)| d.clone())
                    .collect();
                let MrpRunOutput {
                    planned_orders,
                    results,
                    exceptions,
                    dependent_demand,
                } = mrp_engine::run_mrp(today, &demand_only, &snapshots)
                    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;

                // Persist dependent demand (parent linkage TBD — for Phase 6
                // we store without parent FK since the engine doesn't track
                // it; future phases can correlate via planned-order graph).
                for d in &dependent_demand {
                    mrp_repo::insert_demand(
                        tx,
                        NewMrpDemandInput {
                            run_id: run.id,
                            item_id: d.item_id,
                            quantity: d.quantity,
                            due_date: d.due_date,
                            source: "explosion",
                            parent_demand_id: None,
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                }

                // Persist results.
                for r in &results {
                    mrp_repo::insert_result(
                        tx,
                        NewMrpResult {
                            run_id: run.id,
                            item_id: r.item_id,
                            gross_requirement: r.gross_requirement,
                            on_hand: r.on_hand,
                            safety_stock: r.safety_stock,
                            net_requirement: r.net_requirement,
                            planned_qty: r.planned_qty,
                            required_by: r.required_by,
                            lot_sizing: &r.lot_sizing,
                            explosion_depth: r.explosion_depth,
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                }
                for e in &exceptions {
                    mrp_repo::insert_exception(
                        tx,
                        NewMrpException {
                            run_id: run.id,
                            item_id: e.item_id,
                            classification: e.kind.as_str(),
                            detail: &e.detail,
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                }

                // Persist planned orders.
                let mut planned_production = Vec::new();
                let mut planned_purchase = Vec::new();
                for o in &planned_orders {
                    match o.source {
                        SourceKind::Produce => {
                            let row = mrp_repo::insert_planned_production(
                                tx,
                                NewPlannedProductionOrder {
                                    run_id: run.id,
                                    item_id: o.item_id,
                                    quantity: o.quantity,
                                    required_by: o.required_by,
                                    start_by: o.start_by,
                                    status: "Planned",
                                },
                            )
                            .await
                            .map_err(ApiError::from)?;
                            planned_production.push(row);
                        }
                        SourceKind::Purchase => {
                            let row = mrp_repo::insert_planned_purchase(
                                tx,
                                NewPlannedPurchaseRequisition {
                                    run_id: run.id,
                                    item_id: o.item_id,
                                    quantity: o.quantity,
                                    required_by: o.required_by,
                                    order_by: o.start_by,
                                    preferred_vendor_id: None,
                                    status: "Planned",
                                },
                            )
                            .await
                            .map_err(ApiError::from)?;
                            planned_purchase.push(row);
                        }
                    }
                }

                let total_planned = planned_production.len() + planned_purchase.len();
                let exception_count = exceptions.len() as i32;
                mrp_repo::complete_run(
                    tx,
                    run.id,
                    snapshots.len() as i32,
                    exception_count,
                    total_planned as i32,
                    now,
                )
                .await
                .map_err(ApiError::from)?;
                // Notify the planner when the run produced exceptions so
                // they surface in /notifications without polling /mrp/runs.
                if exception_count > 0 {
                    let _ = mrp_storage::repos::notifications::insert(
                        tx,
                        mrp_storage::models::notifications::NewNotification {
                            user_id,
                            kind: "mrp_exception",
                            subject: &format!(
                                "MRP run {} produced {} exceptions",
                                run.id, exception_count
                            ),
                            body: &format!(
                                "Plant {} run {} completed with {} exceptions across {} SKUs.",
                                req.plant_id, run.id, exception_count, snapshots.len()
                            ),
                            data: serde_json::json!({
                                "run_id": run.id,
                                "exception_count": exception_count,
                                "planned_order_count": total_planned,
                            }),
                            severity: "warning",
                        },
                    )
                    .await;
                }
                let final_exceptions = mrp_repo::list_exceptions(tx, run.id)
                    .await
                    .map_err(ApiError::from)?;

                Ok(MrpRunResponse {
                    run_id: run.id,
                    plant_id: req.plant_id,
                    status: "Completed".into(),
                    sku_count: snapshots.len() as i32,
                    exception_count,
                    planned_order_count: total_planned as i32,
                    planned_production_orders: planned_production,
                    planned_purchase_requisitions: planned_purchase,
                    exceptions: final_exceptions,
                })
            }
            .scope_boxed()
        })
        .await?;
    Ok(HttpResponse::Ok().json(result))
}

#[utoipa::path(
    get, path = "/mrp/runs/{id}", tag = "mrp",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Run id")),
    responses(
        (status = 200, description = "Run with full result set."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/mrp/runs/{id}")]
pub async fn get_run(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Mrp, Action::Read))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let run = mrp_repo::find_run(&mut conn, id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("mrp run"))?;
    let results = mrp_repo::list_results(&mut conn, id).await.map_err(ApiError::from)?;
    let exceptions = mrp_repo::list_exceptions(&mut conn, id).await.map_err(ApiError::from)?;
    let production = mrp_repo::list_planned_production(&mut conn, id).await.map_err(ApiError::from)?;
    let purchases = mrp_repo::list_planned_purchases(&mut conn, id).await.map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(serde_json::json!({
        "run": run,
        "results": results,
        "exceptions": exceptions,
        "planned_production_orders": production,
        "planned_purchase_requisitions": purchases,
    })))
}

#[utoipa::path(
    get, path = "/mrp/runs/{id}/exceptions", tag = "mrp",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Run id")),
    responses((status = 200, description = "Exception list."))
)]
#[get("/mrp/runs/{id}/exceptions")]
pub async fn list_exceptions(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Mrp, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = mrp_repo::list_exceptions(&mut conn, path.into_inner())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(rows))
}

#[utoipa::path(
    post, path = "/mrp/planned-orders/{id}/release", tag = "mrp",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Planned production order id")),
    responses((status = 200, description = "Order released."))
)]
#[post("/mrp/planned-orders/{id}/release")]
pub async fn release_planned_order(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Mrp, Action::Release))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = mrp_repo::release_planned_production(
        &mut conn,
        path.into_inner(),
        principal.user_id,
        Utc::now(),
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(row))
}

#[utoipa::path(
    post, path = "/mrp/planned-requisitions/{id}/release", tag = "mrp",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Planned purchase requisition id")),
    responses((status = 200, description = "Requisition released."))
)]
#[post("/mrp/planned-requisitions/{id}/release")]
pub async fn release_planned_requisition(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Mrp, Action::Release))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = mrp_repo::release_planned_purchase(
        &mut conn,
        path.into_inner(),
        principal.user_id,
        Utc::now(),
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(row))
}

// --------------------------------------------------------------------------
// helpers
// --------------------------------------------------------------------------

async fn find_active_bom_components(
    tx: &mut diesel_async::AsyncPgConnection,
    item_id: i64,
) -> Result<Option<Vec<BomComponentSnapshot>>, ApiError> {
    use diesel::prelude::*;
    use diesel_async::RunQueryDsl;
    use mrp_storage::schema::{bom_components, boms};
    let bom = boms::table
        .filter(boms::deleted_at.is_null())
        .filter(boms::parent_item_id.eq(item_id))
        .filter(boms::status.eq("Active"))
        .select(mrp_storage::models::items::Bom::as_select())
        .first(tx)
        .await
        .optional()
        .map_err(ApiError::from)?;
    let bom = match bom {
        Some(b) => b,
        None => return Ok(None),
    };
    let components = bom_components::table
        .filter(bom_components::deleted_at.is_null())
        .filter(bom_components::bom_id.eq(bom.id))
        .order(bom_components::sequence.asc())
        .select(mrp_storage::models::items::BomComponent::as_select())
        .load(tx)
        .await
        .map_err(ApiError::from)?;
    Ok(Some(
        components
            .into_iter()
            .map(|c| BomComponentSnapshot {
                child_item_id: c.child_item_id,
                quantity_per: c.quantity_per,
                scrap_pct: c.scrap_pct,
            })
            .collect(),
    ))
}

async fn find_active_routing_present(
    tx: &mut diesel_async::AsyncPgConnection,
    item_id: i64,
) -> Result<bool, ApiError> {
    use diesel::prelude::*;
    use diesel_async::RunQueryDsl;
    use mrp_storage::schema::routings;
    let count: i64 = routings::table
        .filter(routings::deleted_at.is_null())
        .filter(routings::item_id.eq(item_id))
        .filter(routings::status.eq("Active"))
        .count()
        .get_result(tx)
        .await
        .map_err(ApiError::from)?;
    Ok(count > 0)
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

impl MrpRunRequest {
    fn clone_for_tx(&self) -> Self {
        Self {
            plant_id: self.plant_id,
            horizon_days: self.horizon_days,
            demands: self.demands.clone(),
            notes: self.notes.clone(),
        }
    }
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(create_run)
        .service(get_run)
        .service(list_exceptions)
        .service(release_planned_order)
        .service(release_planned_requisition);
}
