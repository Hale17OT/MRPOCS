//! Phase 8 production execution endpoints.

use actix_web::{get, post, web, HttpResponse};
use chrono::{NaiveDate, Utc};
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::AsyncConnection;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_storage::models::inventory::{NewInventoryBalance, NewInventoryTransaction, NewCostLayer};
use mrp_storage::models::production::*;
use mrp_storage::repos::inventory as inv_repo;
use mrp_storage::repos::items as items_repo;
use mrp_storage::repos::production as prod_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

use crate::middleware::{require_plant_access, Principal};
use crate::AppState;

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateProductionOrderRequest {
    #[validate(length(min = 1, max = 64))]
    pub order_number: String,
    pub item_id: i64,
    pub plant_id: i64,
    pub warehouse_id: i64,
    pub quantity: Decimal,
    #[serde(with = "mrp_common::datetime::date")]
    pub required_by: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub start_by: NaiveDate,
    pub planned_order_id: Option<i64>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct MaterialIssueRequest {
    pub item_id: i64,
    pub warehouse_id: i64,
    pub quantity: Decimal,
    pub lot_number: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CompletionRequest {
    pub quantity: Decimal,
    /// Optional lot number for the finished-good batch.
    pub lot_number: Option<String>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CompletionResult {
    pub completion: ProductionCompletion,
    pub order: ProductionOrder,
}

#[utoipa::path(
    post, path = "/production-orders", tag = "production",
    security(("bearer" = [])),
    request_body = CreateProductionOrderRequest,
    responses((status = 201, description = "Production order created in Planned state.", body = ProductionOrder))
)]
#[post("/production-orders")]
pub async fn create_production_order(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateProductionOrderRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Production, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    if req.quantity <= Decimal::ZERO {
        return Err(ApiError::new(ErrorCode::Validation, "quantity must be > 0"));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    require_plant_access(&mut conn, &principal, req.plant_id).await?;
    let _item = items_repo::find_item(&mut conn, req.item_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("item"))?;
    // Resolve the currently Active BOM and routing for the FG and link the
    // production order to them. Subsequent BOM/routing changes will not
    // retroactively re-link this order — the planning intent is fixed at
    // create time.
    use diesel::prelude::*;
    use diesel_async::RunQueryDsl;
    use mrp_storage::schema::{boms, routings};
    let active_bom_id: Option<i64> = boms::table
        .filter(boms::deleted_at.is_null())
        .filter(boms::parent_item_id.eq(req.item_id))
        .filter(boms::status.eq("Active"))
        .select(boms::id)
        .first::<i64>(&mut conn)
        .await
        .optional()
        .map_err(ApiError::from)?;
    let active_routing_id: Option<i64> = routings::table
        .filter(routings::deleted_at.is_null())
        .filter(routings::item_id.eq(req.item_id))
        .filter(routings::status.eq("Active"))
        .select(routings::id)
        .first::<i64>(&mut conn)
        .await
        .optional()
        .map_err(ApiError::from)?;
    let row = prod_repo::insert_order(
        &mut conn,
        NewProductionOrder {
            order_number: &req.order_number,
            item_id: req.item_id,
            plant_id: req.plant_id,
            warehouse_id: req.warehouse_id,
            quantity: req.quantity,
            status: "Planned",
            required_by: req.required_by,
            start_by: req.start_by,
            planned_order_id: req.planned_order_id,
            bom_id: active_bom_id,
            routing_id: active_routing_id,
            created_by: Some(principal.user_id),
            notes: req.notes.as_deref().unwrap_or(""),
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(row))
}

#[utoipa::path(
    get, path = "/production-orders/{id}", tag = "production",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Order id")),
    responses(
        (status = 200, description = "Production order.", body = ProductionOrder),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/production-orders/{id}")]
pub async fn get_production_order(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Production, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = prod_repo::find_order(&mut conn, path.into_inner())
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("production order"))?;
    require_plant_access(&mut conn, &principal, row.plant_id).await?;
    Ok(HttpResponse::Ok().json(row))
}

#[utoipa::path(
    post, path = "/production-orders/{id}/release", tag = "production",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Order id")),
    responses((status = 200, description = "Released.", body = ProductionOrder))
)]
#[post("/production-orders/{id}/release")]
pub async fn release_order(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Production, Action::Release))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let now = Utc::now();
    let order_id = path.into_inner();
    // Plant-scope check against the existing order's plant.
    if let Some(existing) = prod_repo::find_order(&mut conn, order_id)
        .await
        .map_err(ApiError::from)?
    {
        require_plant_access(&mut conn, &principal, existing.plant_id).await?;
    }
    let row = prod_repo::set_order_status(
        &mut conn,
        order_id,
        "Planned",
        "Released",
        Some(principal.user_id),
        Some(now),
        None,
        now,
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| ApiError::new(ErrorCode::InvalidState, "order is not in Planned"))?;
    // Snapshot the active routing operations onto the order so later
    // changes to the routing do not retroactively affect execution. Best
    // effort: if no active routing exists, we leave the snapshot empty
    // and a `RoutingMissing` exception will already have been raised by
    // the MRP run that produced this order.
    use diesel::prelude::*;
    use diesel_async::RunQueryDsl;
    use mrp_storage::schema::{production_order_operations, routing_operations, routings};
    let routing = routings::table
        .filter(routings::deleted_at.is_null())
        .filter(routings::item_id.eq(row.item_id))
        .filter(routings::status.eq("Active"))
        .select(mrp_storage::models::items::Routing::as_select())
        .first(&mut conn)
        .await
        .optional()
        .map_err(ApiError::from)?;
    if let Some(r) = routing {
        let ops = routing_operations::table
            .filter(routing_operations::deleted_at.is_null())
            .filter(routing_operations::routing_id.eq(r.id))
            .order(routing_operations::sequence.asc())
            .select(mrp_storage::models::items::RoutingOperation::as_select())
            .load::<mrp_storage::models::items::RoutingOperation>(&mut conn)
            .await
            .map_err(ApiError::from)?;
        for op in ops {
            diesel::insert_into(production_order_operations::table)
                .values((
                    production_order_operations::production_order_id.eq(row.id),
                    production_order_operations::sequence.eq(op.sequence),
                    production_order_operations::work_center_id.eq(op.work_center_id),
                    production_order_operations::setup_minutes.eq(op.setup_minutes),
                    production_order_operations::run_minutes_per_unit.eq(op.run_minutes_per_unit),
                    production_order_operations::status.eq("Pending"),
                ))
                .execute(&mut conn)
                .await
                .map_err(ApiError::from)?;
        }
    }
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "production_orders",
            record_pk: &row.id.to_string(),
            action: "release",
            before_data: None,
            after_data: Some(serde_json::json!({"status": row.status})),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Ok().json(row))
}

#[utoipa::path(
    post, path = "/production-orders/{id}/issue-materials", tag = "production",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Order id")),
    request_body = MaterialIssueRequest,
    responses(
        (status = 200, description = "Material issued; inventory drawn down."),
        (status = 409, description = "Insufficient inventory.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/production-orders/{id}/issue-materials")]
pub async fn issue_materials(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<MaterialIssueRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Production, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    if req.quantity <= Decimal::ZERO {
        return Err(ApiError::new(ErrorCode::Validation, "quantity must be > 0"));
    }
    let po_id = path.into_inner();
    let user_id = principal.user_id;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    // Plant-scope check up front against the order's home plant.
    if let Some(existing) = prod_repo::find_order(&mut conn, po_id)
        .await
        .map_err(ApiError::from)?
    {
        require_plant_access(&mut conn, &principal, existing.plant_id).await?;
    }
    let result = (&mut *conn)
        .transaction::<_, ApiError, _>(|tx| {
            let req = req.clone_for_tx();
            async move {
                let order = prod_repo::find_order(tx, po_id)
                    .await
                    .map_err(ApiError::from)?
                    .ok_or_else(|| ApiError::not_found("production order"))?;
                if !matches!(order.status.as_str(), "Released" | "InProgress") {
                    return Err(ApiError::new(
                        ErrorCode::InvalidState,
                        format!("order must be Released or InProgress, currently {}", order.status),
                    ));
                }
                let item = items_repo::find_item(tx, req.item_id)
                    .await
                    .map_err(ApiError::from)?
                    .ok_or_else(|| ApiError::not_found("item"))?;
                let lot_id = if item.lot_tracked {
                    let lot_number = req.lot_number.as_deref().ok_or_else(|| {
                        ApiError::new(
                            ErrorCode::Validation,
                            format!("lot_number required for lot-tracked item '{}'", item.sku),
                        )
                    })?;
                    let lot = inv_repo::upsert_lot(
                        tx,
                        mrp_storage::models::inventory::NewInventoryLot {
                            item_id: item.id,
                            lot_number,
                            vendor_id: None,
                            expiry_date: None,
                            notes: "",
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                    Some(lot.id)
                } else {
                    None
                };
                let balance = inv_repo::find_balance(
                    tx,
                    item.id,
                    req.warehouse_id,
                    None,
                    lot_id,
                    None,
                    "Available",
                )
                .await
                .map_err(ApiError::from)?
                .ok_or_else(|| ApiError::new(ErrorCode::Conflict, "no Available balance"))?;
                if req.quantity > balance.quantity {
                    return Err(ApiError::new(
                        ErrorCode::Conflict,
                        format!(
                            "insufficient inventory: requested {} have {}",
                            req.quantity, balance.quantity
                        ),
                    ));
                }
                let trans = inv_repo::insert_transaction(
                    tx,
                    NewInventoryTransaction {
                        movement_kind: "Issue",
                        item_id: item.id,
                        warehouse_id: req.warehouse_id,
                        bin_location_id: None,
                        lot_id,
                        serial_id: None,
                        status_before: Some("Available"),
                        status_after: "Available",
                        quantity: -req.quantity,
                        unit_cost: balance.avg_unit_cost,
                        source_doc_type: Some("ProductionOrder"),
                        source_doc_id: Some(order.id),
                        performed_by: Some(user_id),
                        notes: "",
                    },
                )
                .await
                .map_err(ApiError::from)?;
                inv_repo::apply_balance_delta(
                    tx,
                    balance.id,
                    -req.quantity,
                    balance.avg_unit_cost,
                    Utc::now(),
                )
                .await
                .map_err(ApiError::from)?;
                let issue = prod_repo::insert_issue(
                    tx,
                    NewMaterialIssue {
                        production_order_id: order.id,
                        item_id: item.id,
                        warehouse_id: req.warehouse_id,
                        quantity: req.quantity,
                        issued_by: Some(user_id),
                        inventory_tx_id: Some(trans.id),
                    },
                )
                .await
                .map_err(ApiError::from)?;
                if order.status == "Released" {
                    prod_repo::set_order_status(
                        tx,
                        order.id,
                        "Released",
                        "InProgress",
                        order.released_by,
                        order.released_at,
                        None,
                        Utc::now(),
                    )
                    .await
                    .map_err(ApiError::from)?;
                }
                Ok(issue)
            }
            .scope_boxed()
        })
        .await?;
    Ok(HttpResponse::Ok().json(result))
}

#[utoipa::path(
    post, path = "/production-orders/{id}/complete", tag = "production",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Order id")),
    request_body = CompletionRequest,
    responses(
        (status = 200, description = "Completion posted; finished goods added to inventory.", body = CompletionResult),
        (status = 409, description = "Conflict.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/production-orders/{id}/complete")]
pub async fn complete_order(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<CompletionRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Production, Action::Approve))?;
    body.validate()?;
    let req = body.into_inner();
    if req.quantity <= Decimal::ZERO {
        return Err(ApiError::new(ErrorCode::Validation, "quantity must be > 0"));
    }
    let po_id = path.into_inner();
    let user_id = principal.user_id;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    // Plant-scope check up front against the order's home plant.
    if let Some(existing) = prod_repo::find_order(&mut conn, po_id)
        .await
        .map_err(ApiError::from)?
    {
        require_plant_access(&mut conn, &principal, existing.plant_id).await?;
    }
    let keyring_arc = state.keyring.clone();
    let result = (&mut *conn)
        .transaction::<_, ApiError, _>(|tx| {
            let req = req.clone_for_tx();
            let keyring = keyring_arc.clone();
            async move {
                let keyring = keyring.as_ref();
                let order = prod_repo::find_order(tx, po_id)
                    .await
                    .map_err(ApiError::from)?
                    .ok_or_else(|| ApiError::not_found("production order"))?;
                if !matches!(order.status.as_str(), "Released" | "InProgress") {
                    return Err(ApiError::new(
                        ErrorCode::InvalidState,
                        format!("order must be Released or InProgress, currently {}", order.status),
                    ));
                }
                let remaining = order.quantity - order.quantity_completed;
                if req.quantity > remaining {
                    return Err(ApiError::new(
                        ErrorCode::Conflict,
                        format!(
                            "completion qty {} exceeds remaining {}",
                            req.quantity, remaining
                        ),
                    ));
                }
                let item = items_repo::find_item(tx, order.item_id)
                    .await
                    .map_err(ApiError::from)?
                    .ok_or_else(|| ApiError::not_found("item"))?;
                let lot_id = if item.lot_tracked {
                    let lot_number = req.lot_number.as_deref().ok_or_else(|| {
                        ApiError::new(
                            ErrorCode::Validation,
                            format!("lot_number required for lot-tracked item '{}'", item.sku),
                        )
                    })?;
                    let lot = inv_repo::upsert_lot(
                        tx,
                        mrp_storage::models::inventory::NewInventoryLot {
                            item_id: item.id,
                            lot_number,
                            vendor_id: None,
                            expiry_date: None,
                            notes: "",
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                    Some(lot.id)
                } else {
                    None
                };
                // Finished goods enter inventory at standard cost (Phase 9
                // computes the variance; Phase 8 uses the item's standard cost).
                let unit_cost = item.standard_cost;
                let trans = inv_repo::insert_transaction(
                    tx,
                    NewInventoryTransaction {
                        movement_kind: "ProductionIn",
                        item_id: item.id,
                        warehouse_id: order.warehouse_id,
                        bin_location_id: None,
                        lot_id,
                        serial_id: None,
                        status_before: None,
                        status_after: "Available",
                        quantity: req.quantity,
                        unit_cost,
                        source_doc_type: Some("ProductionOrder"),
                        source_doc_id: Some(order.id),
                        performed_by: Some(user_id),
                        notes: req.notes.as_deref().unwrap_or(""),
                    },
                )
                .await
                .map_err(ApiError::from)?;
                if matches!(item.valuation_method.as_str(), "FIFO" | "LIFO") {
                    inv_repo::insert_cost_layer(
                        tx,
                        NewCostLayer {
                            item_id: item.id,
                            warehouse_id: order.warehouse_id,
                            qty_received: req.quantity,
                            qty_remaining: req.quantity,
                            unit_cost,
                            source_tx_id: Some(trans.id),
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                }
                let existing = inv_repo::find_balance(
                    tx,
                    item.id,
                    order.warehouse_id,
                    None,
                    lot_id,
                    None,
                    "Available",
                )
                .await
                .map_err(ApiError::from)?;
                match existing {
                    Some(b) => {
                        let new_avg = if item.valuation_method == "WAVG" {
                            let total = (b.quantity * b.avg_unit_cost) + (req.quantity * unit_cost);
                            ((total) / (b.quantity + req.quantity)).round_dp(4)
                        } else {
                            b.avg_unit_cost
                        };
                        inv_repo::apply_balance_delta(
                            tx,
                            b.id,
                            req.quantity,
                            new_avg,
                            Utc::now(),
                        )
                        .await
                        .map_err(ApiError::from)?;
                    }
                    None => {
                        inv_repo::upsert_balance(
                            tx,
                            NewInventoryBalance {
                                item_id: item.id,
                                warehouse_id: order.warehouse_id,
                                bin_location_id: None,
                                lot_id,
                                serial_id: None,
                                status: "Available",
                                quantity: req.quantity,
                                avg_unit_cost: unit_cost,
                            },
                        )
                        .await
                        .map_err(ApiError::from)?;
                    }
                }
                let completion = prod_repo::insert_completion(
                    tx,
                    NewProductionCompletion {
                        production_order_id: order.id,
                        quantity: req.quantity,
                        completed_by: Some(user_id),
                        inventory_tx_id: Some(trans.id),
                        notes: req.notes.as_deref().unwrap_or(""),
                    },
                )
                .await
                .map_err(ApiError::from)?;
                // Post completion journal voucher: Dr Inventory (1100) /
                // Cr Work in Process (1110) at standard cost. Material
                // issued to WIP earlier offsets the WIP credit.
                let completion_value = (req.quantity * unit_cost).round_dp(2);
                if completion_value > Decimal::ZERO {
                    post_completion_voucher(tx, &completion, completion_value, user_id, keyring).await?;
                    // AR automation parity with AP. Each production
                    // completion targets an internal-customer AR
                    // invoice priced at standard cost. The trigger is
                    // idempotent: a second invocation for the same
                    // `(ProductionCompletion, completion.id)` source
                    // doc returns the existing row instead of
                    // double-posting.
                    post_ar_for_completion(tx, &completion, completion_value, user_id, keyring).await?;
                }
                // Auto-record variance rows against the latest cost rollup
                // for the produced item. Standard amounts come from rollup
                // × completed quantity; actual amounts default to standard
                // when no Phase-9 actual-cost feed is available yet so the
                // ledger stays balanced and downstream variance reports
                // reflect explicit zero-variance posts rather than missing
                // rows.
                if let Some(rollup) =
                    mrp_storage::repos::finance::latest_cost_rollup(tx, order.item_id)
                        .await
                        .map_err(ApiError::from)?
                {
                    use mrp_storage::models::finance::NewVarianceRecord;
                    let qty = req.quantity;
                    for (kind, std_unit) in [
                        ("Material", rollup.material_cost),
                        ("Labour", rollup.labour_cost),
                        ("Overhead", rollup.overhead_cost),
                    ] {
                        let std_amount = (std_unit * qty).round_dp(2);
                        // Seal first so the variance row lands with
                        // populated envelope columns from creation.
                        let sealed = crate::finance::seal_amount(
                            keyring,
                            &serde_json::json!({
                                "production_order_id": order.id,
                                "variance_kind": kind,
                                "standard_amount": std_amount,
                                "actual_amount": std_amount,
                                "variance": Decimal::ZERO,
                            }),
                        )?;
                        let _row = mrp_storage::repos::finance::insert_variance(
                            tx,
                            NewVarianceRecord {
                                production_order_id: order.id,
                                variance_kind: kind,
                                standard_amount: std_amount,
                                actual_amount: std_amount,
                                variance: Decimal::ZERO,
                                voucher_id: None,
                                seal_key_version: Some(sealed.key_version),
                                seal_wrap_nonce: Some(sealed.wrap_nonce.as_slice()),
                                seal_wrapped_dek: Some(sealed.wrapped_dek.as_slice()),
                                seal_payload_nonce: Some(sealed.payload_nonce.as_slice()),
                                seal_ciphertext: Some(sealed.ciphertext.as_slice()),
                            },
                        )
                        .await
                        .map_err(ApiError::from)?;
                    }
                }
                let updated_order = prod_repo::add_quantity_completed(tx, order.id, req.quantity)
                    .await
                    .map_err(ApiError::from)?;
                // If fully completed, move to Completed.
                let updated_order = if updated_order.quantity_completed >= updated_order.quantity {
                    prod_repo::set_order_status(
                        tx,
                        updated_order.id,
                        &updated_order.status,
                        "Completed",
                        updated_order.released_by,
                        updated_order.released_at,
                        Some(Utc::now()),
                        Utc::now(),
                    )
                    .await
                    .map_err(ApiError::from)?
                    .unwrap_or(updated_order)
                } else {
                    updated_order
                };
                Ok(CompletionResult {
                    completion,
                    order: updated_order,
                })
            }
            .scope_boxed()
        })
        .await?;
    {
        let mut conn = state.pool.get().await.map_err(pool_err)?;
        mrp_storage::repos::audit::record(
            &mut conn,
            mrp_storage::repos::audit::NewAuditEvent {
                actor_user_id: Some(principal.user_id),
                actor_label: None,
                table_name: "production_orders",
                record_pk: &result.order.id.to_string(),
                action: "approve",
                before_data: None,
                after_data: Some(serde_json::json!({
                    "completion_id": result.completion.id,
                    "quantity": result.completion.quantity,
                    "status": result.order.status,
                    "quantity_completed": result.order.quantity_completed,
                })),
                request_id: None,
                ip_address: None,
            },
        )
        .await;
    }
    Ok(HttpResponse::Ok().json(result))
}

impl MaterialIssueRequest {
    fn clone_for_tx(&self) -> Self {
        Self {
            item_id: self.item_id,
            warehouse_id: self.warehouse_id,
            quantity: self.quantity,
            lot_number: self.lot_number.clone(),
        }
    }
}

impl CompletionRequest {
    fn clone_for_tx(&self) -> Self {
        Self {
            quantity: self.quantity,
            lot_number: self.lot_number.clone(),
            notes: self.notes.clone(),
        }
    }
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(create_production_order)
        .service(get_production_order)
        .service(release_order)
        .service(issue_materials)
        .service(complete_order);
}

/// Post the completion journal voucher: Dr Inventory (1100) / Cr WIP (1110).
async fn post_completion_voucher(
    tx: &mut diesel_async::AsyncPgConnection,
    completion: &ProductionCompletion,
    amount: Decimal,
    user_id: i64,
    keyring: &mrp_crypto::KeyRing,
) -> Result<(), ApiError> {
    use mrp_storage::models::finance::NewJournalVoucher;
    use mrp_storage::repos::finance as fin_repo;
    let inventory = fin_repo::find_account_by_code(tx, "1100")
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::internal("GL account 1100 (Inventory) missing"))?;
    let wip = fin_repo::find_account_by_code(tx, "1110")
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::internal("GL account 1110 (Work in Process) missing"))?;
    let seq = fin_repo::next_voucher_number(tx).await.map_err(ApiError::from)? + 1;
    let voucher_number = format!("JV-{:08}", seq);
    let voucher = fin_repo::insert_voucher(
        tx,
        NewJournalVoucher {
            voucher_number: &voucher_number,
            voucher_date: Utc::now().date_naive(),
            description: &format!("Production completion {}", completion.id),
            source_doc_type: "ProductionCompletion",
            source_doc_id: completion.id,
            status: "Posted",
            posted_by: Some(user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    crate::finance::insert_sealed_voucher_line(
        keyring,
        tx,
        voucher.id,
        1,
        inventory.id,
        amount,
        Decimal::ZERO,
        "FG to inventory",
    )
    .await?;
    crate::finance::insert_sealed_voucher_line(
        keyring,
        tx,
        voucher.id,
        2,
        wip.id,
        Decimal::ZERO,
        amount,
        "Relieve WIP",
    )
    .await?;
    Ok(())
}

/// AR auto-generation for a production completion.
///
/// Event semantics
/// ---------------
/// Production completion of an item against an in-progress order is the
/// trigger. We treat completion as a fulfilment event against an
/// internal customer (`INTERNAL/PROD/{order_id}`). Each completion row
/// gets a single AR invoice + balanced GL voucher:
///
///   Dr Accounts Receivable (1300) — completion_value
///       Cr Sales Revenue       (4100) — completion_value
///
/// Idempotency
/// -----------
/// The trigger is keyed on `(ProductionCompletion, completion.id)`. A
/// second invocation finds the existing row (via the partial unique
/// index `ar_invoices_source_doc_unique`) and returns it unchanged.
async fn post_ar_for_completion(
    tx: &mut diesel_async::AsyncPgConnection,
    completion: &ProductionCompletion,
    amount: Decimal,
    user_id: i64,
    keyring: &mrp_crypto::KeyRing,
) -> Result<(), ApiError> {
    use mrp_storage::models::finance::NewJournalVoucher;
    use mrp_storage::repos::finance as fin_repo;
    if amount <= Decimal::ZERO {
        return Ok(());
    }
    // Idempotency guard: skip if an AR row already exists for this
    // completion. We don't rely on the partial unique alone so we can
    // give callers a deterministic "already posted" path.
    if fin_repo::find_ar_by_source(tx, "ProductionCompletion", completion.id)
        .await
        .map_err(ApiError::from)?
        .is_some()
    {
        return Ok(());
    }
    let ar_account = fin_repo::find_account_by_code(tx, "1300")
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::internal("GL account 1300 (Accounts Receivable) missing"))?;
    let sales = fin_repo::find_account_by_code(tx, "4100")
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::internal("GL account 4100 (Sales Revenue) missing"))?;
    let seq = fin_repo::next_voucher_number(tx).await.map_err(ApiError::from)? + 1;
    let voucher_number = format!("JV-{:08}", seq);
    let voucher = fin_repo::insert_voucher(
        tx,
        NewJournalVoucher {
            voucher_number: &voucher_number,
            voucher_date: Utc::now().date_naive(),
            description: &format!(
                "AR post for production completion {}",
                completion.id
            ),
            source_doc_type: "ProductionCompletion",
            source_doc_id: completion.id,
            status: "Posted",
            posted_by: Some(user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    crate::finance::insert_sealed_voucher_line(
        keyring,
        tx,
        voucher.id,
        1,
        ar_account.id,
        amount,
        Decimal::ZERO,
        "AR receivable",
    )
    .await?;
    crate::finance::insert_sealed_voucher_line(
        keyring,
        tx,
        voucher.id,
        2,
        sales.id,
        Decimal::ZERO,
        amount,
        "Sales revenue at standard",
    )
    .await?;
    // Net-30 default; explicit AR scoping by config could move this
    // into system_parameters later.
    let due_date = Utc::now().date_naive() + chrono::Duration::days(30);
    let customer = format!("INTERNAL/PROD/{}", completion.production_order_id);
    let notes = format!(
        "auto-generated by production completion {}",
        completion.id
    );
    // Seal the AR amount payload first so the row is born with its
    // inline envelope columns populated.
    let ar_payload = serde_json::json!({
        "customer_label": customer,
        "amount": amount,
        "voucher_id": voucher.id,
        "source_doc_type": "ProductionCompletion",
        "source_doc_id": completion.id,
    });
    let sealed_ar = crate::finance::seal_amount(keyring, &ar_payload)?;
    let _ar = fin_repo::insert_ar_invoice(
        tx,
        mrp_storage::models::finance::NewArInvoice {
            customer_label: &customer,
            amount,
            due_date,
            voucher_id: Some(voucher.id),
            status: "Open",
            notes: &notes,
            source_doc_type: Some("ProductionCompletion"),
            source_doc_id: Some(completion.id),
            seal_key_version: Some(sealed_ar.key_version),
            seal_wrap_nonce: Some(sealed_ar.wrap_nonce.as_slice()),
            seal_wrapped_dek: Some(sealed_ar.wrapped_dek.as_slice()),
            seal_payload_nonce: Some(sealed_ar.payload_nonce.as_slice()),
            seal_ciphertext: Some(sealed_ar.ciphertext.as_slice()),
        },
    )
    .await
    .map_err(ApiError::from)?;
    mrp_storage::repos::audit::record(
        tx,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(user_id),
            actor_label: None,
            table_name: "ar_invoices",
            record_pk: &completion.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(serde_json::json!({
                "source_doc_type": "ProductionCompletion",
                "source_doc_id": completion.id,
                "amount": amount,
                "voucher_id": voucher.id,
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(())
}
