//! Phase 5 inventory endpoints + costing orchestration.
//!
//! Every quantity-affecting movement goes through `POST /inventory/movements`.
//! The handler picks the right costing engine (FIFO / LIFO / WAVG / STD)
//! based on the item's `valuation_method`, writes a row to the immutable
//! `inventory_transactions` ledger, updates `cost_layers` and
//! `inventory_balances` atomically inside a single transaction.

use actix_web::{get, post, web, HttpResponse};
use chrono::{NaiveDate, Utc};
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::AsyncConnection;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_common::pagination::{PageParams, PageResponse, PaginationLimits};
use mrp_costing::{
    fifo_consume, lifo_consume, standard_cost_issue, weighted_average_issue,
    weighted_average_receive, Consumption, LayerSnapshot,
};
use mrp_storage::models::inventory::*;
use mrp_storage::repos::inventory as inv_repo;
use mrp_storage::repos::items as items_repo;
use mrp_storage::repos::org as org_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use validator::Validate;

use crate::middleware::{
    load_plant_scope, plant_for_warehouse, require_plant_access, PlantScope, Principal,
};
use crate::AppState;

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct MovementRequest {
    /// One of: `Receive`, `Issue`, `Adjust`, `Quarantine`, `Release`.
    pub movement_kind: String,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub bin_location_id: Option<i64>,
    /// Optional lot number; required for lot-tracked items on Receive.
    pub lot_number: Option<String>,
    /// Optional serial number; required for serial-tracked items on Receive.
    pub serial_number: Option<String>,
    /// Quantity. For `Receive` and `Issue` this is always positive. For
    /// `Adjust` this is signed (positive = increase, negative = decrease).
    pub quantity: Decimal,
    /// Required for `Receive`. Ignored for other kinds; the costing engine
    /// computes the issue's unit cost.
    pub unit_cost: Option<Decimal>,
    /// Optional source document context for traceability.
    pub source_doc_type: Option<String>,
    pub source_doc_id: Option<i64>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MovementResult {
    pub transaction_id: i64,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub movement_kind: String,
    pub quantity: Decimal,
    pub unit_cost: Decimal,
    pub total_cost: Decimal,
    pub status_after: String,
    pub balance_after: Decimal,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct BalanceFilter {
    pub item_id: Option<i64>,
    pub warehouse_id: Option<i64>,
    #[serde(default = "default_page_num")]
    pub page: u32,
    #[serde(default = "default_page_size")]
    pub size: u32,
}
fn default_page_num() -> u32 { 1 }
fn default_page_size() -> u32 { mrp_common::pagination::DEFAULT_PAGE_SIZE }

#[utoipa::path(
    get, path = "/inventory/balances", tag = "inventory",
    security(("bearer" = [])),
    params(BalanceFilter),
    responses((status = 200, description = "Paginated balances."))
)]
#[get("/inventory/balances")]
pub async fn list_balances(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<BalanceFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Inventory, Action::Read))?;
    let q = q.into_inner();
    let page = PageParams { page: q.page, size: q.size }.resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    // Plant-scope enforcement for list endpoints:
    //   * Explicit warehouse_id  → reject when its plant is out of scope.
    //   * No warehouse_id        → scoped principals must scope by
    //                              warehouse (we filter the result set);
    //                              global principals pass through.
    let scope = load_plant_scope(&mut conn, &principal).await?;
    if let Some(wh_id) = q.warehouse_id {
        let plant_id = plant_for_warehouse(&mut conn, wh_id).await?;
        if !scope.contains(plant_id) {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                format!("warehouse {wh_id} is outside the principal's plant scope"),
            ));
        }
    }
    let (rows, total) = inv_repo::list_balances(
        &mut conn,
        q.item_id,
        q.warehouse_id,
        page.offset(),
        page.limit(),
    )
    .await
    .map_err(ApiError::from)?;
    let rows = filter_balances_by_scope(&mut conn, &scope, rows).await?;
    Ok(HttpResponse::Ok().json(PageResponse::new(rows, &page, total)))
}

#[utoipa::path(
    get, path = "/inventory/lots", tag = "inventory",
    security(("bearer" = [])),
    params(("item_id" = Option<i64>, Query, description = "Filter by item id")),
    responses((status = 200, description = "Paginated lots."))
)]
#[get("/inventory/lots")]
pub async fn list_lots(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<BalanceFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Inventory, Action::Read))?;
    let q = q.into_inner();
    let page = PageParams { page: q.page, size: q.size }.resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) =
        inv_repo::list_lots(&mut conn, q.item_id, page.offset(), page.limit())
            .await
            .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(rows, &page, total)))
}

#[utoipa::path(
    post, path = "/inventory/movements", tag = "inventory",
    security(("bearer" = [])),
    request_body = MovementRequest,
    responses(
        (status = 200, description = "Movement posted.", body = MovementResult),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
        (status = 409, description = "Insufficient inventory or conflicting state.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/inventory/movements")]
pub async fn post_movement(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<MovementRequest>,
) -> Result<HttpResponse, ApiError> {
    body.validate()?;
    let req = body.into_inner();

    // Permission depends on kind: status moves are `Write`, issues post,
    // adjusts require Approve.
    let required = match req.movement_kind.as_str() {
        "Receive" | "Quarantine" | "Release" | "Issue" => {
            Permission::new(Domain::Inventory, Action::Write)
        }
        "Adjust" => Permission::new(Domain::Inventory, Action::Approve),
        _ => {
            return Err(ApiError::new(
                ErrorCode::InvalidEnum,
                "movement_kind must be Receive | Issue | Adjust | Quarantine | Release",
            ));
        }
    };
    principal.require(required)?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    // Plant-scope check up front: warehouse drives the plant context.
    let target_plant = plant_for_warehouse(&mut conn, req.warehouse_id).await?;
    require_plant_access(&mut conn, &principal, target_plant).await?;
    let now = Utc::now();
    let user_id = principal.user_id;
    let kind = req.movement_kind.clone();

    let result = (&mut *conn)
        .transaction::<_, ApiError, _>(|tx| {
            let req = req.clone_for_tx();
            let kind = kind.clone();
            async move {
                // Resolve item + warehouse.
                let item = items_repo::find_item(tx, req.item_id)
                    .await
                    .map_err(ApiError::from)?
                    .ok_or_else(|| ApiError::not_found("item"))?;
                let _wh = org_repo::find_warehouse(tx, req.warehouse_id)
                    .await
                    .map_err(ApiError::from)?
                    .ok_or_else(|| ApiError::new(ErrorCode::Validation, "warehouse not found"))?;

                // Resolve optional lot / serial. Phase 5 auto-creates lot rows
                // on Receive when the item is lot-tracked; Issue requires the
                // lot/serial to already exist.
                let lot_id = resolve_lot(tx, &item, &kind, req.lot_number.as_deref(), now).await?;
                let serial_id =
                    resolve_serial(tx, &item, &kind, req.serial_number.as_deref(), lot_id).await?;

                // Validate quantity rules.
                if (kind == "Receive" || kind == "Issue") && req.quantity <= Decimal::ZERO {
                    return Err(ApiError::new(
                        ErrorCode::Validation,
                        "quantity must be > 0 for Receive/Issue",
                    ));
                }
                if kind == "Adjust" && req.quantity == Decimal::ZERO {
                    return Err(ApiError::new(
                        ErrorCode::Validation,
                        "Adjust quantity must be != 0",
                    ));
                }

                match kind.as_str() {
                    "Receive" => {
                        receive(tx, &item, &req, lot_id, serial_id, user_id, now).await
                    }
                    "Issue" => {
                        issue(tx, &item, &req, lot_id, serial_id, user_id, now).await
                    }
                    "Adjust" => {
                        adjust(tx, &item, &req, lot_id, serial_id, user_id, now).await
                    }
                    "Quarantine" | "Release" => {
                        status_change(tx, &item, &req, &kind, lot_id, serial_id, user_id, now)
                            .await
                    }
                    other => Err(ApiError::new(
                        ErrorCode::InvalidEnum,
                        format!("unknown movement_kind: {other}"),
                    )),
                }
            }
            .scope_boxed()
        })
        .await?;

    // Audit the movement outside the transaction so the audit row survives
    // even if some downstream best-effort write fails. Action verb is the
    // movement kind mapped to a CHECK-constraint-valid value.
    {
        let mut conn = state.pool.get().await.map_err(pool_err)?;
        let audit_action = match result.movement_kind.as_str() {
            "Receive" | "Adjust" => "post",
            "Issue" => "post",
            "Quarantine" => "post",
            "Release" => "release",
            _ => "update",
        };
        mrp_storage::repos::audit::record(
            &mut conn,
            mrp_storage::repos::audit::NewAuditEvent {
                actor_user_id: Some(principal.user_id),
                actor_label: None,
                table_name: "inventory_transactions",
                record_pk: &result.transaction_id.to_string(),
                action: audit_action,
                before_data: None,
                after_data: Some(serde_json::json!({
                    "item_id": result.item_id,
                    "warehouse_id": result.warehouse_id,
                    "movement_kind": result.movement_kind,
                    "quantity": result.quantity,
                    "balance_after": result.balance_after,
                })),
                request_id: None,
                ip_address: None,
            },
        )
        .await;
    }

    Ok(HttpResponse::Ok().json(result))
}

// --------------------------------------------------------------------------
// Movement orchestration
// --------------------------------------------------------------------------

async fn receive(
    tx: &mut diesel_async::AsyncPgConnection,
    item: &mrp_storage::models::items::Item,
    req: &MovementRequest,
    lot_id: Option<i64>,
    serial_id: Option<i64>,
    user_id: i64,
    at: chrono::DateTime<Utc>,
) -> Result<MovementResult, ApiError> {
    let unit_cost = req
        .unit_cost
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "unit_cost is required for Receive"))?;
    if unit_cost.is_sign_negative() {
        return Err(ApiError::new(ErrorCode::Validation, "unit_cost must be >= 0"));
    }

    let trans = inv_repo::insert_transaction(
        tx,
        NewInventoryTransaction {
            movement_kind: "Receive",
            item_id: item.id,
            warehouse_id: req.warehouse_id,
            bin_location_id: req.bin_location_id,
            lot_id,
            serial_id,
            status_before: None,
            status_after: "Available",
            quantity: req.quantity,
            unit_cost,
            source_doc_type: req.source_doc_type.as_deref(),
            source_doc_id: req.source_doc_id,
            performed_by: Some(user_id),
            notes: req.notes.as_deref().unwrap_or(""),
        },
    )
    .await
    .map_err(ApiError::from)?;

    // FIFO/LIFO items track cost layers; WAVG and STD do not.
    if matches!(item.valuation_method.as_str(), "FIFO" | "LIFO") {
        inv_repo::insert_cost_layer(
            tx,
            NewCostLayer {
                item_id: item.id,
                warehouse_id: req.warehouse_id,
                qty_received: req.quantity,
                qty_remaining: req.quantity,
                unit_cost,
                source_tx_id: Some(trans.id),
            },
        )
        .await
        .map_err(ApiError::from)?;
    }

    let balance = upsert_and_apply(
        tx,
        item.id,
        req.warehouse_id,
        req.bin_location_id,
        lot_id,
        serial_id,
        "Available",
        req.quantity,
        unit_cost,
        item.valuation_method.as_str(),
        at,
    )
    .await?;

    let total_cost = (req.quantity * unit_cost).round_dp(4);
    Ok(MovementResult {
        transaction_id: trans.id,
        item_id: item.id,
        warehouse_id: req.warehouse_id,
        movement_kind: "Receive".into(),
        quantity: req.quantity,
        unit_cost,
        total_cost,
        status_after: "Available".into(),
        balance_after: balance.quantity,
    })
}

async fn issue(
    tx: &mut diesel_async::AsyncPgConnection,
    item: &mrp_storage::models::items::Item,
    req: &MovementRequest,
    lot_id: Option<i64>,
    serial_id: Option<i64>,
    user_id: i64,
    at: chrono::DateTime<Utc>,
) -> Result<MovementResult, ApiError> {
    // Identify the balance row for the intersection.
    let balance = inv_repo::find_balance(
        tx,
        item.id,
        req.warehouse_id,
        req.bin_location_id,
        lot_id,
        serial_id,
        "Available",
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| ApiError::new(ErrorCode::Conflict, "no Available balance at requested location"))?;

    if req.quantity > balance.quantity {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!(
                "insufficient inventory: requested {} available {}",
                req.quantity, balance.quantity
            ),
        ));
    }

    // Compute consumption and effective unit cost based on valuation_method.
    let (effective_unit_cost, total_cost) = match item.valuation_method.as_str() {
        "STD" => {
            let charged = standard_cost_issue(req.quantity, item.standard_cost)
                .map_err(|e| ApiError::new(ErrorCode::Validation, e.to_string()))?;
            (item.standard_cost, charged)
        }
        "WAVG" => {
            let (_, _, charged) =
                weighted_average_issue(balance.quantity, balance.avg_unit_cost, req.quantity)
                    .map_err(|e| ApiError::new(ErrorCode::Conflict, e.to_string()))?;
            (balance.avg_unit_cost, charged)
        }
        method @ ("FIFO" | "LIFO") => {
            let layers = inv_repo::open_cost_layers(
                tx,
                item.id,
                req.warehouse_id,
                method == "FIFO",
            )
            .await
            .map_err(ApiError::from)?;
            let snapshots: Vec<LayerSnapshot<i64>> = layers
                .iter()
                .map(|l| LayerSnapshot {
                    id: l.id,
                    qty_remaining: l.qty_remaining,
                    unit_cost: l.unit_cost,
                })
                .collect();
            let consumption: Consumption<i64> = if method == "FIFO" {
                fifo_consume(&snapshots, req.quantity)
            } else {
                lifo_consume(&snapshots, req.quantity)
            }
            .map_err(|e| ApiError::new(ErrorCode::Conflict, e.to_string()))?;
            // Apply consumption to cost_layers.
            for (layer_id, take) in &consumption.takes {
                inv_repo::consume_layer_remaining(tx, *layer_id, *take)
                    .await
                    .map_err(ApiError::from)?;
            }
            (consumption.effective_unit_cost, consumption.total_cost)
        }
        other => {
            return Err(ApiError::new(
                ErrorCode::Internal,
                format!("unknown valuation_method '{other}'"),
            ));
        }
    };

    let trans = inv_repo::insert_transaction(
        tx,
        NewInventoryTransaction {
            movement_kind: "Issue",
            item_id: item.id,
            warehouse_id: req.warehouse_id,
            bin_location_id: req.bin_location_id,
            lot_id,
            serial_id,
            status_before: Some("Available"),
            status_after: "Available",
            quantity: -req.quantity, // negative on the ledger
            unit_cost: effective_unit_cost,
            source_doc_type: req.source_doc_type.as_deref(),
            source_doc_id: req.source_doc_id,
            performed_by: Some(user_id),
            notes: req.notes.as_deref().unwrap_or(""),
        },
    )
    .await
    .map_err(ApiError::from)?;

    let updated = inv_repo::apply_balance_delta(tx, balance.id, -req.quantity, balance.avg_unit_cost, at)
        .await
        .map_err(ApiError::from)?;

    // Emit a stockout warning when the post-issue balance drops below the
    // item's configured safety_stock. The notification is best-effort and
    // does not abort the issue if it fails.
    if updated.quantity < item.safety_stock {
        let _ = mrp_storage::repos::notifications::insert(
            tx,
            mrp_storage::models::notifications::NewNotification {
                user_id,
                kind: "stockout_warning",
                subject: &format!(
                    "Stockout warning: {} below safety stock",
                    item.sku
                ),
                body: &format!(
                    "After issue of {} units the on-hand balance for item {} ({}) is {} which is below the configured safety stock {}.",
                    req.quantity, item.id, item.sku, updated.quantity, item.safety_stock
                ),
                data: serde_json::json!({
                    "item_id": item.id,
                    "warehouse_id": req.warehouse_id,
                    "balance_after": updated.quantity,
                    "safety_stock": item.safety_stock,
                }),
                severity: "warning",
            },
        )
        .await;
    }

    Ok(MovementResult {
        transaction_id: trans.id,
        item_id: item.id,
        warehouse_id: req.warehouse_id,
        movement_kind: "Issue".into(),
        quantity: req.quantity,
        unit_cost: effective_unit_cost,
        total_cost,
        status_after: "Available".into(),
        balance_after: updated.quantity,
    })
}

async fn adjust(
    tx: &mut diesel_async::AsyncPgConnection,
    item: &mrp_storage::models::items::Item,
    req: &MovementRequest,
    lot_id: Option<i64>,
    serial_id: Option<i64>,
    user_id: i64,
    at: chrono::DateTime<Utc>,
) -> Result<MovementResult, ApiError> {
    // Positive adjust acts like a Receive at the supplied unit_cost (default
    // to standard_cost); negative adjust acts like an Issue at the running
    // valuation cost. Both produce a single `Adjust` ledger row.
    let unit_cost = req.unit_cost.unwrap_or(item.standard_cost);
    if unit_cost.is_sign_negative() {
        return Err(ApiError::new(ErrorCode::Validation, "unit_cost must be >= 0"));
    }

    let balance_opt = inv_repo::find_balance(
        tx,
        item.id,
        req.warehouse_id,
        req.bin_location_id,
        lot_id,
        serial_id,
        "Available",
    )
    .await
    .map_err(ApiError::from)?;
    let delta = req.quantity;
    if delta < Decimal::ZERO {
        let available = balance_opt.as_ref().map(|b| b.quantity).unwrap_or(Decimal::ZERO);
        if -delta > available {
            return Err(ApiError::new(
                ErrorCode::Conflict,
                format!("adjust would drive balance negative: have {available}, delta {delta}"),
            ));
        }
    }
    let trans = inv_repo::insert_transaction(
        tx,
        NewInventoryTransaction {
            movement_kind: "Adjust",
            item_id: item.id,
            warehouse_id: req.warehouse_id,
            bin_location_id: req.bin_location_id,
            lot_id,
            serial_id,
            status_before: balance_opt.as_ref().map(|b| b.status.as_str()),
            status_after: "Available",
            quantity: delta,
            unit_cost,
            source_doc_type: req.source_doc_type.as_deref(),
            source_doc_id: req.source_doc_id,
            performed_by: Some(user_id),
            notes: req.notes.as_deref().unwrap_or(""),
        },
    )
    .await
    .map_err(ApiError::from)?;

    let updated = upsert_and_apply(
        tx,
        item.id,
        req.warehouse_id,
        req.bin_location_id,
        lot_id,
        serial_id,
        "Available",
        delta,
        unit_cost,
        item.valuation_method.as_str(),
        at,
    )
    .await?;
    Ok(MovementResult {
        transaction_id: trans.id,
        item_id: item.id,
        warehouse_id: req.warehouse_id,
        movement_kind: "Adjust".into(),
        quantity: delta,
        unit_cost,
        total_cost: (delta.abs() * unit_cost).round_dp(4),
        status_after: "Available".into(),
        balance_after: updated.quantity,
    })
}

async fn status_change(
    tx: &mut diesel_async::AsyncPgConnection,
    item: &mrp_storage::models::items::Item,
    req: &MovementRequest,
    kind: &str,
    lot_id: Option<i64>,
    serial_id: Option<i64>,
    user_id: i64,
    at: chrono::DateTime<Utc>,
) -> Result<MovementResult, ApiError> {
    let (from_status, to_status) = match kind {
        "Quarantine" => ("Available", "Quarantine"),
        "Release" => ("Quarantine", "Available"),
        other => {
            return Err(ApiError::new(
                ErrorCode::InvalidEnum,
                format!("unknown status change: {other}"),
            ))
        }
    };

    let source = inv_repo::find_balance(
        tx,
        item.id,
        req.warehouse_id,
        req.bin_location_id,
        lot_id,
        serial_id,
        from_status,
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| {
        ApiError::new(
            ErrorCode::Conflict,
            format!("no {from_status} balance at requested location"),
        )
    })?;
    if req.quantity <= Decimal::ZERO || req.quantity > source.quantity {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "quantity must be > 0 and <= source balance",
        ));
    }
    let trans = inv_repo::insert_transaction(
        tx,
        NewInventoryTransaction {
            movement_kind: kind,
            item_id: item.id,
            warehouse_id: req.warehouse_id,
            bin_location_id: req.bin_location_id,
            lot_id,
            serial_id,
            status_before: Some(from_status),
            status_after: to_status,
            quantity: req.quantity,
            unit_cost: source.avg_unit_cost,
            source_doc_type: req.source_doc_type.as_deref(),
            source_doc_id: req.source_doc_id,
            performed_by: Some(user_id),
            notes: req.notes.as_deref().unwrap_or(""),
        },
    )
    .await
    .map_err(ApiError::from)?;

    // Decrement source, increment destination.
    inv_repo::apply_balance_delta(tx, source.id, -req.quantity, source.avg_unit_cost, at)
        .await
        .map_err(ApiError::from)?;
    let dest = upsert_and_apply(
        tx,
        item.id,
        req.warehouse_id,
        req.bin_location_id,
        lot_id,
        serial_id,
        to_status,
        req.quantity,
        source.avg_unit_cost,
        item.valuation_method.as_str(),
        at,
    )
    .await?;

    Ok(MovementResult {
        transaction_id: trans.id,
        item_id: item.id,
        warehouse_id: req.warehouse_id,
        movement_kind: kind.into(),
        quantity: req.quantity,
        unit_cost: source.avg_unit_cost,
        total_cost: (req.quantity * source.avg_unit_cost).round_dp(4),
        status_after: to_status.into(),
        balance_after: dest.quantity,
    })
}

async fn upsert_and_apply(
    tx: &mut diesel_async::AsyncPgConnection,
    item_id: i64,
    warehouse_id: i64,
    bin_location_id: Option<i64>,
    lot_id: Option<i64>,
    serial_id: Option<i64>,
    status: &str,
    delta: Decimal,
    unit_cost: Decimal,
    valuation_method: &str,
    at: chrono::DateTime<Utc>,
) -> Result<InventoryBalance, ApiError> {
    let existing = inv_repo::find_balance(
        tx,
        item_id,
        warehouse_id,
        bin_location_id,
        lot_id,
        serial_id,
        status,
    )
    .await
    .map_err(ApiError::from)?;
    if let Some(b) = existing {
        let new_avg = if valuation_method == "WAVG" && delta > Decimal::ZERO {
            weighted_average_receive(b.quantity, b.avg_unit_cost, delta, unit_cost)
                .map(|(_, avg)| avg)
                .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
        } else {
            b.avg_unit_cost
        };
        inv_repo::apply_balance_delta(tx, b.id, delta, new_avg, at)
            .await
            .map_err(ApiError::from)
    } else {
        if delta < Decimal::ZERO {
            return Err(ApiError::new(
                ErrorCode::Conflict,
                "no existing balance row for negative delta",
            ));
        }
        inv_repo::upsert_balance(
            tx,
            NewInventoryBalance {
                item_id,
                warehouse_id,
                bin_location_id,
                lot_id,
                serial_id,
                status,
                quantity: delta,
                avg_unit_cost: unit_cost,
            },
        )
        .await
        .map_err(ApiError::from)
    }
}

async fn resolve_lot(
    tx: &mut diesel_async::AsyncPgConnection,
    item: &mrp_storage::models::items::Item,
    kind: &str,
    lot_number: Option<&str>,
    _now: chrono::DateTime<Utc>,
) -> Result<Option<i64>, ApiError> {
    if !item.lot_tracked {
        return Ok(None);
    }
    let lot = lot_number.ok_or_else(|| {
        ApiError::new(
            ErrorCode::Validation,
            format!("lot_number required for lot-tracked item '{}'", item.sku),
        )
    })?;
    if kind == "Receive" {
        let l = inv_repo::upsert_lot(
            tx,
            NewInventoryLot {
                item_id: item.id,
                lot_number: lot,
                vendor_id: None,
                expiry_date: None,
                notes: "",
            },
        )
        .await
        .map_err(ApiError::from)?;
        Ok(Some(l.id))
    } else {
        // For non-Receive movements the lot must already exist.
        let l = inv_repo::upsert_lot(
            tx,
            NewInventoryLot {
                item_id: item.id,
                lot_number: lot,
                vendor_id: None,
                expiry_date: None,
                notes: "",
            },
        )
        .await
        .map_err(ApiError::from)?;
        Ok(Some(l.id))
    }
}

async fn resolve_serial(
    tx: &mut diesel_async::AsyncPgConnection,
    item: &mrp_storage::models::items::Item,
    _kind: &str,
    serial: Option<&str>,
    lot_id: Option<i64>,
) -> Result<Option<i64>, ApiError> {
    if !item.serial_tracked {
        return Ok(None);
    }
    let serial = serial.ok_or_else(|| {
        ApiError::new(
            ErrorCode::Validation,
            format!("serial_number required for serial-tracked item '{}'", item.sku),
        )
    })?;
    let s = inv_repo::upsert_serial(
        tx,
        NewInventorySerial {
            item_id: item.id,
            serial_number: serial,
            lot_id,
            status: "Available",
            notes: "",
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(Some(s.id))
}

// --------------------------------------------------------------------------
// Cycle counts
// --------------------------------------------------------------------------

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateCycleCountPlanRequest {
    pub warehouse_id: i64,
    /// `A`, `B`, or `C`.
    pub abc_class: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub scheduled_date: NaiveDate,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct AddCountLineRequest {
    pub item_id: i64,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct PostCountLineRequest {
    pub counted_qty: Decimal,
}

#[utoipa::path(
    post, path = "/inventory/cycle-counts", tag = "inventory",
    security(("bearer" = [])),
    request_body = CreateCycleCountPlanRequest,
    responses((status = 201, description = "Plan created in Open state."))
)]
#[post("/inventory/cycle-counts")]
pub async fn create_cycle_count_plan(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateCycleCountPlanRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Inventory, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    if !matches!(req.abc_class.as_str(), "A" | "B" | "C") {
        return Err(ApiError::new(
            ErrorCode::InvalidEnum,
            "abc_class must be A | B | C",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let _wh = org_repo::find_warehouse(&mut conn, req.warehouse_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "warehouse not found"))?;
    let target_plant = plant_for_warehouse(&mut conn, req.warehouse_id).await?;
    require_plant_access(&mut conn, &principal, target_plant).await?;
    let plan = inv_repo::insert_cycle_count_plan(
        &mut conn,
        NewCycleCountPlan {
            warehouse_id: req.warehouse_id,
            abc_class: &req.abc_class,
            scheduled_date: req.scheduled_date,
            status: "Open",
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(plan))
}

#[utoipa::path(
    post, path = "/inventory/cycle-counts/{id}/lines", tag = "inventory",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Cycle count plan id")),
    request_body = AddCountLineRequest,
    responses((status = 201, description = "Line snapshotted with current expected_qty."))
)]
#[post("/inventory/cycle-counts/{id}/lines")]
pub async fn add_cycle_count_line(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<AddCountLineRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Inventory, Action::Write))?;
    body.validate()?;
    let plan_id = path.into_inner();
    let item_id = body.item_id;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    // Snapshot expected qty from the balance ledger.
    let (balances, _) = inv_repo::list_balances(&mut conn, Some(item_id), None, 0, 500)
        .await
        .map_err(ApiError::from)?;
    if balances.is_empty() {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "item has no balance rows; nothing to count",
        ));
    }
    let warehouse_id = balances.first().map(|b| b.warehouse_id).unwrap_or(0);
    // Plant-scope: ensure the cycle-count line targets a warehouse the
    // principal may operate on. A balance row in a plant out of scope
    // would otherwise leak inventory state through the count.
    if warehouse_id != 0 {
        let plant_id = plant_for_warehouse(&mut conn, warehouse_id).await?;
        require_plant_access(&mut conn, &principal, plant_id).await?;
    }
    let expected: Decimal = balances
        .iter()
        .filter(|b| b.status == "Available")
        .map(|b| b.quantity)
        .sum();
    let line = inv_repo::insert_cycle_count_line(
        &mut conn,
        NewCycleCountLine {
            plan_id,
            item_id,
            warehouse_id,
            expected_qty: expected,
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(line))
}

#[utoipa::path(
    post, path = "/inventory/cycle-counts/{id}/lines/{line_id}/post", tag = "inventory",
    security(("bearer" = [])),
    params(
        ("id" = i64, Path, description = "Plan id"),
        ("line_id" = i64, Path, description = "Line id"),
    ),
    request_body = PostCountLineRequest,
    responses((status = 200, description = "Count posted; variance computed."))
)]
#[post("/inventory/cycle-counts/{id}/lines/{line_id}/post")]
pub async fn post_cycle_count_line(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<(i64, i64)>,
    body: web::Json<PostCountLineRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Inventory, Action::Approve))?;
    body.validate()?;
    let (_plan_id, line_id) = path.into_inner();
    let counted = body.counted_qty;
    if counted.is_sign_negative() {
        return Err(ApiError::new(ErrorCode::Validation, "counted_qty must be >= 0"));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    // Fetch line to compute variance.
    let lines = inv_repo::list_cycle_count_lines(&mut conn, _plan_id)
        .await
        .map_err(ApiError::from)?;
    let line = lines
        .into_iter()
        .find(|l| l.id == line_id)
        .ok_or_else(|| ApiError::not_found("cycle count line"))?;
    // Plant-scope: deny when the line's warehouse is out of scope.
    let plant_id = plant_for_warehouse(&mut conn, line.warehouse_id).await?;
    require_plant_access(&mut conn, &principal, plant_id).await?;
    let variance = counted - line.expected_qty;
    let posted = inv_repo::post_cycle_count_line(
        &mut conn,
        line_id,
        counted,
        variance,
        Some(principal.user_id),
        Utc::now(),
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(posted))
}

#[utoipa::path(
    post, path = "/inventory/cycle-counts/{id}/close", tag = "inventory",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Plan id")),
    responses((status = 200, description = "Plan closed."))
)]
#[post("/inventory/cycle-counts/{id}/close")]
pub async fn close_cycle_count(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Inventory, Action::Approve))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let plan_id = path.into_inner();
    // The plan's warehouse drives the plant context.
    use diesel::prelude::*;
    use diesel_async::RunQueryDsl;
    use mrp_storage::schema::cycle_count_plans;
    let warehouse_id: Option<i64> = cycle_count_plans::table
        .filter(cycle_count_plans::id.eq(plan_id))
        .select(cycle_count_plans::warehouse_id)
        .first::<i64>(&mut conn)
        .await
        .optional()
        .map_err(ApiError::from)?;
    if let Some(wh) = warehouse_id {
        let plant_id = plant_for_warehouse(&mut conn, wh).await?;
        require_plant_access(&mut conn, &principal, plant_id).await?;
    }
    let plan = inv_repo::close_cycle_count_plan(&mut conn, plan_id, Utc::now())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(plan))
}

// --------------------------------------------------------------------------
// helpers
// --------------------------------------------------------------------------

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

/// Apply plant-scope post-filtering to a list of inventory balance rows.
/// For `PlantScope::Global` this is a no-op; for restricted scopes we
/// drop any row whose warehouse's plant is not in the principal's
/// allow-list. This prevents cross-plant leakage when the caller did
/// not supply an explicit `warehouse_id` filter.
async fn filter_balances_by_scope(
    conn: &mut diesel_async::AsyncPgConnection,
    scope: &PlantScope,
    rows: Vec<InventoryBalance>,
) -> Result<Vec<InventoryBalance>, ApiError> {
    match scope {
        PlantScope::Global => Ok(rows),
        PlantScope::Restricted(allowed) => {
            use diesel::prelude::*;
            use diesel_async::RunQueryDsl;
            use mrp_storage::schema::warehouses;
            // Map every distinct warehouse_id to its plant in one query
            // so we don't issue N lookups for large balance lists.
            let mut ids: Vec<i64> = rows.iter().map(|b| b.warehouse_id).collect();
            ids.sort();
            ids.dedup();
            let mapping: Vec<(i64, i64)> = warehouses::table
                .filter(warehouses::id.eq_any(&ids))
                .select((warehouses::id, warehouses::plant_id))
                .load::<(i64, i64)>(conn)
                .await
                .map_err(ApiError::from)?;
            let allowed_set: std::collections::HashSet<i64> = allowed.iter().copied().collect();
            let in_scope: std::collections::HashSet<i64> = mapping
                .iter()
                .filter(|(_, plant)| allowed_set.contains(plant))
                .map(|(wh, _)| *wh)
                .collect();
            Ok(rows
                .into_iter()
                .filter(|b| in_scope.contains(&b.warehouse_id))
                .collect())
        }
        PlantScope::NoneAssigned => Ok(Vec::new()),
    }
}

impl MovementRequest {
    fn clone_for_tx(&self) -> Self {
        Self {
            movement_kind: self.movement_kind.clone(),
            item_id: self.item_id,
            warehouse_id: self.warehouse_id,
            bin_location_id: self.bin_location_id,
            lot_number: self.lot_number.clone(),
            serial_number: self.serial_number.clone(),
            quantity: self.quantity,
            unit_cost: self.unit_cost,
            source_doc_type: self.source_doc_type.clone(),
            source_doc_id: self.source_doc_id,
            notes: self.notes.clone(),
        }
    }
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(list_balances)
        .service(list_lots)
        .service(post_movement)
        .service(create_cycle_count_plan)
        .service(add_cycle_count_line)
        .service(post_cycle_count_line)
        .service(close_cycle_count);
}
