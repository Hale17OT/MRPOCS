//! Phase 7 procurement endpoints.
//!
//! Three-way match orchestration is the heart of this module:
//!   PO line (ordered)  ↔  Receipt lines (received)  ↔  Invoice lines (billed)
//! Outcome is one of:
//!   * `Matched`                  — exact agreement.
//!   * `MatchedWithinTolerance`   — variances within per-vendor tolerance bands.
//!   * `Exception`                — variances exceed tolerance; AP hold applied.
//!
//! Tolerances default to zero (exact match) and may be overridden per-vendor
//! via `qty_tolerance_pct`, `price_tolerance_pct`, `recv_tolerance_days`.

use actix_web::{get, post, web, HttpResponse};
use chrono::{NaiveDate, Utc};
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::AsyncConnection;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_storage::models::inventory::{NewInventoryTransaction, NewCostLayer, NewInventoryBalance};
use mrp_storage::models::procurement::*;
use mrp_storage::repos::inventory as inv_repo;
use mrp_storage::repos::items as items_repo;
use mrp_storage::repos::procurement as proc_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use validator::Validate;

use crate::middleware::{require_plant_access, Principal};
use crate::AppState;

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreatePoRequest {
    pub vendor_id: i64,
    pub plant_id: i64,
    #[validate(length(min = 1, max = 64))]
    pub po_number: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub order_date: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub required_by: NaiveDate,
    #[validate(length(min = 3, max = 3))]
    pub currency: Option<String>,
    pub lines: Vec<CreatePoLineRequest>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema, Clone)]
pub struct CreatePoLineRequest {
    pub line_number: i32,
    pub item_id: i64,
    pub quantity_ordered: Decimal,
    pub unit_price: Decimal,
    pub expected_warehouse_id: Option<i64>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct ReceiptRequest {
    #[validate(length(min = 1, max = 64))]
    pub receipt_number: String,
    pub warehouse_id: i64,
    pub lines: Vec<ReceiptLineRequest>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema, Clone)]
pub struct ReceiptLineRequest {
    pub po_line_id: i64,
    pub quantity: Decimal,
    pub unit_cost: Option<Decimal>,
    pub lot_number: Option<String>,
    pub bin_location_id: Option<i64>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct InvoiceRequest {
    #[validate(length(min = 1, max = 64))]
    pub invoice_number: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub invoice_date: NaiveDate,
    pub lines: Vec<InvoiceLineRequest>,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema, Clone)]
pub struct InvoiceLineRequest {
    pub po_line_id: i64,
    pub quantity: Decimal,
    pub unit_price: Decimal,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PoView {
    pub order: PurchaseOrder,
    pub lines: Vec<PurchaseOrderLine>,
}

// --------------------------------------------------------------------------
// PO CRUD + transitions
// --------------------------------------------------------------------------

#[utoipa::path(
    post, path = "/purchase-orders", tag = "procurement",
    security(("bearer" = [])),
    request_body = CreatePoRequest,
    responses((status = 201, description = "PO created in Draft.", body = PoView))
)]
#[post("/purchase-orders")]
pub async fn create_po(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreatePoRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    if req.lines.is_empty() {
        return Err(ApiError::new(ErrorCode::Validation, "lines must not be empty"));
    }
    if req.required_by < req.order_date {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "required_by must be >= order_date",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    require_plant_access(&mut conn, &principal, req.plant_id).await?;
    let user_id = principal.user_id;
    let result = (&mut *conn)
        .transaction::<_, ApiError, _>(|tx| {
            let req = req.clone_for_tx();
            async move {
                let total: Decimal = req
                    .lines
                    .iter()
                    .map(|l| (l.quantity_ordered * l.unit_price).round_dp(2))
                    .sum();
                let po = proc_repo::insert_po(
                    tx,
                    NewPurchaseOrder {
                        po_number: &req.po_number,
                        vendor_id: req.vendor_id,
                        plant_id: req.plant_id,
                        status: "Draft",
                        order_date: req.order_date,
                        required_by: req.required_by,
                        currency: req.currency.as_deref().unwrap_or("USD"),
                        notes: req.notes.as_deref().unwrap_or(""),
                        total_amount: total,
                        created_by: Some(user_id),
                    },
                )
                .await
                .map_err(ApiError::from)?;
                let mut inserted_lines = Vec::new();
                for l in &req.lines {
                    if l.quantity_ordered <= Decimal::ZERO {
                        return Err(ApiError::new(
                            ErrorCode::Validation,
                            "quantity_ordered must be > 0",
                        ));
                    }
                    if l.unit_price.is_sign_negative() {
                        return Err(ApiError::new(ErrorCode::Validation, "unit_price must be >= 0"));
                    }
                    let _item = items_repo::find_item(tx, l.item_id)
                        .await
                        .map_err(ApiError::from)?
                        .ok_or_else(|| {
                            ApiError::new(
                                ErrorCode::Validation,
                                format!("item {} not found", l.item_id),
                            )
                        })?;
                    let line_total = (l.quantity_ordered * l.unit_price).round_dp(2);
                    let row = proc_repo::insert_po_line(
                        tx,
                        NewPurchaseOrderLine {
                            purchase_order_id: po.id,
                            line_number: l.line_number,
                            item_id: l.item_id,
                            quantity_ordered: l.quantity_ordered,
                            unit_price: l.unit_price,
                            line_total,
                            expected_warehouse_id: l.expected_warehouse_id,
                            notes: l.notes.as_deref().unwrap_or(""),
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                    inserted_lines.push(row);
                }
                Ok(PoView { order: po, lines: inserted_lines })
            }
            .scope_boxed()
        })
        .await?;
    Ok(HttpResponse::Created().json(result))
}

#[utoipa::path(
    get, path = "/purchase-orders/{id}", tag = "procurement",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "PO id")),
    responses((status = 200, description = "PO with line list.", body = PoView))
)]
#[get("/purchase-orders/{id}")]
pub async fn get_po(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Read))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let po = proc_repo::find_po(&mut conn, id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("purchase order"))?;
    require_plant_access(&mut conn, &principal, po.plant_id).await?;
    let lines = proc_repo::list_po_lines(&mut conn, id).await.map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PoView { order: po, lines }))
}

#[utoipa::path(
    post, path = "/purchase-orders/{id}/approve", tag = "procurement",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "PO id")),
    responses((status = 200, description = "PO approved.", body = PurchaseOrder))
)]
#[post("/purchase-orders/{id}/approve")]
pub async fn approve_po(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Approve))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    if let Some(existing) = proc_repo::find_po(&mut conn, id)
        .await
        .map_err(ApiError::from)?
    {
        require_plant_access(&mut conn, &principal, existing.plant_id).await?;
    }
    let now = Utc::now();
    let row = proc_repo::set_po_status(
        &mut conn,
        id,
        "Draft",
        "Approved",
        Some(principal.user_id),
        Some(now),
        now,
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| ApiError::new(ErrorCode::InvalidState, "PO is not in Draft status"))?;
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "purchase_orders",
            record_pk: &row.id.to_string(),
            action: "approve",
            before_data: None,
            after_data: Some(serde_json::json!({"status": row.status})),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Ok().json(row))
}

// --------------------------------------------------------------------------
// Receipts (post against PO lines, generate inventory movement transparently)
// --------------------------------------------------------------------------

#[utoipa::path(
    post, path = "/purchase-orders/{id}/receipts", tag = "procurement",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "PO id")),
    request_body = ReceiptRequest,
    responses(
        (status = 201, description = "Receipt posted; inventory updated."),
        (status = 409, description = "Receipt would exceed PO line quantity.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/purchase-orders/{id}/receipts")]
pub async fn post_receipt(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<ReceiptRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Post))?;
    body.validate()?;
    let req = body.into_inner();
    if req.lines.is_empty() {
        return Err(ApiError::new(ErrorCode::Validation, "receipt lines must not be empty"));
    }
    let po_id = path.into_inner();
    let user_id = principal.user_id;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    if let Some(existing) = proc_repo::find_po(&mut conn, po_id)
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
                let po = proc_repo::find_po(tx, po_id)
                    .await
                    .map_err(ApiError::from)?
                    .ok_or_else(|| ApiError::not_found("purchase order"))?;
                if !matches!(po.status.as_str(), "Approved" | "Receiving") {
                    return Err(ApiError::new(
                        ErrorCode::InvalidState,
                        format!("PO must be Approved or Receiving, currently {}", po.status),
                    ));
                }
                let receipt = proc_repo::insert_receipt(
                    tx,
                    NewGoodsReceipt {
                        receipt_number: &req.receipt_number,
                        purchase_order_id: po_id,
                        warehouse_id: req.warehouse_id,
                        received_by: Some(user_id),
                        status: "Posted",
                        notes: req.notes.as_deref().unwrap_or(""),
                    },
                )
                .await
                .map_err(ApiError::from)?;
                let mut receipt_total: Decimal = Decimal::ZERO;
                for l in &req.lines {
                    if l.quantity <= Decimal::ZERO {
                        return Err(ApiError::new(
                            ErrorCode::Validation,
                            "receipt line quantity must be > 0",
                        ));
                    }
                    let po_line = proc_repo::find_po_line(tx, l.po_line_id)
                        .await
                        .map_err(ApiError::from)?
                        .ok_or_else(|| {
                            ApiError::new(
                                ErrorCode::Validation,
                                format!("PO line {} not found", l.po_line_id),
                            )
                        })?;
                    if po_line.purchase_order_id != po_id {
                        return Err(ApiError::new(
                            ErrorCode::Validation,
                            "PO line does not belong to this PO",
                        ));
                    }
                    let remaining = po_line.quantity_ordered - po_line.quantity_received;
                    if l.quantity > remaining {
                        return Err(ApiError::new(
                            ErrorCode::Conflict,
                            format!(
                                "receipt qty {} exceeds remaining {} on PO line {}",
                                l.quantity, remaining, po_line.line_number
                            ),
                        ));
                    }
                    let unit_cost = l.unit_cost.unwrap_or(po_line.unit_price);
                    if unit_cost.is_sign_negative() {
                        return Err(ApiError::new(ErrorCode::Validation, "unit_cost must be >= 0"));
                    }
                    // Resolve item for inventory side effects.
                    let item = items_repo::find_item(tx, po_line.item_id)
                        .await
                        .map_err(ApiError::from)?
                        .ok_or_else(|| ApiError::not_found("item"))?;
                    let lot_id = if item.lot_tracked {
                        let lot_number = l.lot_number.as_deref().ok_or_else(|| {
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
                                vendor_id: Some(po.vendor_id),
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
                    // Write inventory transaction.
                    let trans = inv_repo::insert_transaction(
                        tx,
                        NewInventoryTransaction {
                            movement_kind: "Receive",
                            item_id: item.id,
                            warehouse_id: req.warehouse_id,
                            bin_location_id: l.bin_location_id,
                            lot_id,
                            serial_id: None,
                            status_before: None,
                            status_after: "Available",
                            quantity: l.quantity,
                            unit_cost,
                            source_doc_type: Some("PurchaseOrder"),
                            source_doc_id: Some(po_id),
                            performed_by: Some(user_id),
                            notes: "",
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                    // FIFO/LIFO layer.
                    if matches!(item.valuation_method.as_str(), "FIFO" | "LIFO") {
                        inv_repo::insert_cost_layer(
                            tx,
                            NewCostLayer {
                                item_id: item.id,
                                warehouse_id: req.warehouse_id,
                                qty_received: l.quantity,
                                qty_remaining: l.quantity,
                                unit_cost,
                                source_tx_id: Some(trans.id),
                            },
                        )
                        .await
                        .map_err(ApiError::from)?;
                    }
                    // Balance.
                    let existing = inv_repo::find_balance(
                        tx,
                        item.id,
                        req.warehouse_id,
                        l.bin_location_id,
                        lot_id,
                        None,
                        "Available",
                    )
                    .await
                    .map_err(ApiError::from)?;
                    match existing {
                        Some(b) => {
                            let new_avg = if item.valuation_method == "WAVG" {
                                let total = (b.quantity * b.avg_unit_cost) + (l.quantity * unit_cost);
                                ((total) / (b.quantity + l.quantity)).round_dp(4)
                            } else {
                                b.avg_unit_cost
                            };
                            inv_repo::apply_balance_delta(tx, b.id, l.quantity, new_avg, Utc::now())
                                .await
                                .map_err(ApiError::from)?;
                        }
                        None => {
                            inv_repo::upsert_balance(
                                tx,
                                NewInventoryBalance {
                                    item_id: item.id,
                                    warehouse_id: req.warehouse_id,
                                    bin_location_id: l.bin_location_id,
                                    lot_id,
                                    serial_id: None,
                                    status: "Available",
                                    quantity: l.quantity,
                                    avg_unit_cost: unit_cost,
                                },
                            )
                            .await
                            .map_err(ApiError::from)?;
                        }
                    }
                    // Receipt line.
                    proc_repo::insert_receipt_line(
                        tx,
                        NewGoodsReceiptLine {
                            receipt_id: receipt.id,
                            po_line_id: po_line.id,
                            quantity: l.quantity,
                            lot_id,
                            unit_cost,
                            bin_location_id: l.bin_location_id,
                            inventory_tx_id: Some(trans.id),
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                    proc_repo::add_quantity_received(tx, po_line.id, l.quantity)
                        .await
                        .map_err(ApiError::from)?;
                    receipt_total += (l.quantity * unit_cost).round_dp(2);
                }
                // Bump PO to Receiving if it was Approved.
                if po.status == "Approved" {
                    proc_repo::set_po_status(
                        tx,
                        po_id,
                        "Approved",
                        "Receiving",
                        None,
                        None,
                        Utc::now(),
                    )
                    .await
                    .map_err(ApiError::from)?;
                }
                // Post the GR journal voucher: Dr Inventory (1100) / Cr GR/IR
                // Clearing (1200). Both accounts are part of the baseline
                // chart seeded in Phase 9.
                if receipt_total > Decimal::ZERO {
                    post_receipt_voucher(tx, &receipt, receipt_total, user_id, keyring).await?;
                }
                mrp_storage::repos::audit::record(
                    tx,
                    mrp_storage::repos::audit::NewAuditEvent {
                        actor_user_id: Some(user_id),
                        actor_label: None,
                        table_name: "goods_receipts",
                        record_pk: &receipt.id.to_string(),
                        action: "post",
                        before_data: None,
                        after_data: Some(serde_json::json!({
                            "purchase_order_id": po_id,
                            "warehouse_id": req.warehouse_id,
                            "receipt_total": receipt_total,
                        })),
                        request_id: None,
                        ip_address: None,
                    },
                )
                .await;
                Ok(receipt)
            }
            .scope_boxed()
        })
        .await?;
    Ok(HttpResponse::Created().json(result))
}

// --------------------------------------------------------------------------
// Invoices
// --------------------------------------------------------------------------

#[utoipa::path(
    post, path = "/purchase-orders/{id}/invoices", tag = "procurement",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "PO id")),
    request_body = InvoiceRequest,
    responses((status = 201, description = "Invoice recorded in PendingMatch."))
)]
#[post("/purchase-orders/{id}/invoices")]
pub async fn post_invoice(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<InvoiceRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    let po_id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    if let Some(existing) = proc_repo::find_po(&mut conn, po_id)
        .await
        .map_err(ApiError::from)?
    {
        require_plant_access(&mut conn, &principal, existing.plant_id).await?;
    }
    let result = (&mut *conn)
        .transaction::<_, ApiError, _>(|tx| {
            let req = req.clone_for_tx();
            async move {
                let po = proc_repo::find_po(tx, po_id)
                    .await
                    .map_err(ApiError::from)?
                    .ok_or_else(|| ApiError::not_found("purchase order"))?;
                let total: Decimal = req
                    .lines
                    .iter()
                    .map(|l| (l.quantity * l.unit_price).round_dp(2))
                    .sum();
                let invoice = proc_repo::insert_invoice(
                    tx,
                    NewVendorInvoice {
                        invoice_number: &req.invoice_number,
                        vendor_id: po.vendor_id,
                        purchase_order_id: po_id,
                        invoice_date: req.invoice_date,
                        total_amount: total,
                        currency: &po.currency,
                        status: "PendingMatch",
                        notes: req.notes.as_deref().unwrap_or(""),
                    },
                )
                .await
                .map_err(ApiError::from)?;
                for l in &req.lines {
                    if l.quantity <= Decimal::ZERO {
                        return Err(ApiError::new(ErrorCode::Validation, "qty must be > 0"));
                    }
                    let line_total = (l.quantity * l.unit_price).round_dp(2);
                    proc_repo::insert_invoice_line(
                        tx,
                        NewVendorInvoiceLine {
                            invoice_id: invoice.id,
                            po_line_id: l.po_line_id,
                            quantity: l.quantity,
                            unit_price: l.unit_price,
                            line_total,
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                    proc_repo::add_quantity_invoiced(tx, l.po_line_id, l.quantity)
                        .await
                        .map_err(ApiError::from)?;
                }
                Ok(invoice)
            }
            .scope_boxed()
        })
        .await?;
    Ok(HttpResponse::Created().json(result))
}

// --------------------------------------------------------------------------
// Three-way match
// --------------------------------------------------------------------------

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct MatchRequest {
    pub invoice_id: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MatchView {
    pub invoice_id: i64,
    pub purchase_order_id: i64,
    pub outcome: String,
    pub line_results: Vec<MatchLineDetail>,
}

#[derive(Debug, Serialize, Clone, ToSchema)]
pub struct MatchLineDetail {
    pub po_line_id: i64,
    pub ordered_qty: Decimal,
    pub received_qty: Decimal,
    pub invoiced_qty: Decimal,
    pub ordered_unit_price: Decimal,
    pub invoiced_unit_price: Decimal,
    pub qty_variance_pct: Decimal,
    pub price_variance_pct: Decimal,
    pub status: String,
}

#[utoipa::path(
    post, path = "/purchase-orders/{id}/match", tag = "procurement",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "PO id")),
    request_body = MatchRequest,
    responses(
        (status = 200, description = "Match result.", body = MatchView),
        (status = 404, description = "Invoice or PO not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/purchase-orders/{id}/match")]
pub async fn three_way_match(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<MatchRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Approve))?;
    let po_id = path.into_inner();
    let invoice_id = body.into_inner().invoice_id;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let po = proc_repo::find_po(&mut conn, po_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("purchase order"))?;
    let invoice = proc_repo::find_invoice(&mut conn, invoice_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("invoice"))?;
    if invoice.purchase_order_id != po_id {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "invoice does not belong to this PO",
        ));
    }
    let po_lines = proc_repo::list_po_lines(&mut conn, po_id).await.map_err(ApiError::from)?;
    let invoice_lines = proc_repo::list_invoice_lines(&mut conn, invoice_id)
        .await
        .map_err(ApiError::from)?;
    // Vendor tolerances.
    let vendor = items_repo::find_vendor(&mut conn, po.vendor_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("vendor"))?;
    let qty_tol = vendor.qty_tolerance_pct.unwrap_or(Decimal::ZERO);
    let price_tol = vendor.price_tolerance_pct.unwrap_or(Decimal::ZERO);

    let mut line_results: Vec<MatchLineDetail> = Vec::new();
    let mut overall = "Matched";
    for po_line in &po_lines {
        let inv_line = invoice_lines
            .iter()
            .find(|il| il.po_line_id == po_line.id);
        let invoiced_qty = inv_line.map(|l| l.quantity).unwrap_or(Decimal::ZERO);
        let invoiced_price = inv_line.map(|l| l.unit_price).unwrap_or(Decimal::ZERO);
        let qty_var = pct_variance(po_line.quantity_received, invoiced_qty);
        let price_var = pct_variance(po_line.unit_price, invoiced_price);
        let status = if qty_var.abs() <= Decimal::ZERO && price_var.abs() <= Decimal::ZERO {
            "Matched"
        } else if qty_var.abs() <= qty_tol && price_var.abs() <= price_tol {
            "MatchedWithinTolerance"
        } else {
            "Exception"
        };
        if status == "Exception" {
            overall = "Exception";
        } else if status == "MatchedWithinTolerance" && overall != "Exception" {
            overall = "MatchedWithinTolerance";
        }
        line_results.push(MatchLineDetail {
            po_line_id: po_line.id,
            ordered_qty: po_line.quantity_ordered,
            received_qty: po_line.quantity_received,
            invoiced_qty,
            ordered_unit_price: po_line.unit_price,
            invoiced_unit_price: invoiced_price,
            qty_variance_pct: qty_var,
            price_variance_pct: price_var,
            status: status.into(),
        });
    }

    let detail = json!({
        "lines": line_results.clone(),
        "qty_tolerance_pct": qty_tol,
        "price_tolerance_pct": price_tol,
    });
    proc_repo::insert_match(
        &mut conn,
        NewThreeWayMatchResult {
            invoice_id,
            purchase_order_id: po_id,
            outcome: overall,
            detail,
        },
    )
    .await
    .map_err(ApiError::from)?;
    let new_status = match overall {
        "Exception" => "OnHold",
        _ => "Matched",
    };
    proc_repo::set_invoice_status(&mut conn, invoice_id, new_status)
        .await
        .map_err(ApiError::from)?;
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "vendor_invoices",
            record_pk: &invoice_id.to_string(),
            action: "approve",
            before_data: None,
            after_data: Some(serde_json::json!({
                "purchase_order_id": po_id,
                "outcome": overall,
                "new_status": new_status,
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;

    // On successful match, post the AP-side voucher: Dr GR/IR Clearing /
    // Cr Accounts Payable, and record an ap_invoices entry payable to the
    // vendor. Exceptions stay on hold — no AP posting until reviewed.
    if overall != "Exception" {
        use mrp_storage::models::finance::{NewApInvoice, NewJournalVoucher};
        use mrp_storage::repos::finance as fin_repo;
        let gr_ir = fin_repo::find_account_by_code(&mut conn, "1200")
            .await
            .map_err(ApiError::from)?
            .ok_or_else(|| ApiError::internal("GL account 1200 (GR/IR Clearing) missing"))?;
        let ap = fin_repo::find_account_by_code(&mut conn, "2100")
            .await
            .map_err(ApiError::from)?
            .ok_or_else(|| ApiError::internal("GL account 2100 (Accounts Payable) missing"))?;
        let seq = fin_repo::next_voucher_number(&mut conn)
            .await
            .map_err(ApiError::from)?
            + 1;
        let voucher_number = format!("JV-{:08}", seq);
        let voucher = fin_repo::insert_voucher(
            &mut conn,
            NewJournalVoucher {
                voucher_number: &voucher_number,
                voucher_date: Utc::now().date_naive(),
                description: &format!(
                    "AP post for vendor invoice {}",
                    invoice.invoice_number
                ),
                source_doc_type: "VendorInvoice",
                source_doc_id: invoice.id,
                status: "Posted",
                posted_by: Some(principal.user_id),
            },
        )
        .await
        .map_err(ApiError::from)?;
        crate::finance::insert_sealed_voucher_line(
            state.keyring.as_ref(),
            &mut conn,
            voucher.id,
            1,
            gr_ir.id,
            invoice.total_amount,
            Decimal::ZERO,
            "Clear GR/IR on match",
        )
        .await?;
        crate::finance::insert_sealed_voucher_line(
            state.keyring.as_ref(),
            &mut conn,
            voucher.id,
            2,
            ap.id,
            Decimal::ZERO,
            invoice.total_amount,
            "Owed to vendor",
        )
        .await?;
        // Default due date = today + vendor.payment_terms_days.
        let due_date = (Utc::now().date_naive())
            + chrono::Duration::days(vendor.payment_terms_days as i64);
        // Seal the AP amount envelope before insert so the row carries
        // its tamper evidence from creation. Fail-closed on seal error.
        let ap_payload = serde_json::json!({
            "invoice_id": invoice.id,
            "vendor_id": invoice.vendor_id,
            "amount": invoice.total_amount,
            "voucher_id": voucher.id,
        });
        let sealed_ap = crate::finance::seal_amount(state.keyring.as_ref(), &ap_payload)?;
        let _ap = fin_repo::insert_ap_invoice(
            &mut conn,
            NewApInvoice {
                invoice_id: invoice.id,
                vendor_id: invoice.vendor_id,
                amount: invoice.total_amount,
                due_date,
                voucher_id: Some(voucher.id),
                status: "Open".into(),
                seal_key_version: Some(sealed_ap.key_version),
                seal_wrap_nonce: Some(sealed_ap.wrap_nonce.as_slice()),
                seal_wrapped_dek: Some(sealed_ap.wrapped_dek.as_slice()),
                seal_payload_nonce: Some(sealed_ap.payload_nonce.as_slice()),
                seal_ciphertext: Some(sealed_ap.ciphertext.as_slice()),
            },
        )
        .await
        .map_err(ApiError::from)?;
    }

    Ok(HttpResponse::Ok().json(MatchView {
        invoice_id,
        purchase_order_id: po_id,
        outcome: overall.into(),
        line_results,
    }))
}

fn pct_variance(expected: Decimal, actual: Decimal) -> Decimal {
    if expected == Decimal::ZERO {
        if actual == Decimal::ZERO {
            Decimal::ZERO
        } else {
            Decimal::from(100)
        }
    } else {
        ((actual - expected) / expected * Decimal::from(100)).round_dp(4)
    }
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

impl CreatePoRequest {
    fn clone_for_tx(&self) -> Self {
        Self {
            vendor_id: self.vendor_id,
            plant_id: self.plant_id,
            po_number: self.po_number.clone(),
            order_date: self.order_date,
            required_by: self.required_by,
            currency: self.currency.clone(),
            lines: self.lines.clone(),
            notes: self.notes.clone(),
        }
    }
}

impl ReceiptRequest {
    fn clone_for_tx(&self) -> Self {
        Self {
            receipt_number: self.receipt_number.clone(),
            warehouse_id: self.warehouse_id,
            lines: self.lines.clone(),
            notes: self.notes.clone(),
        }
    }
}

impl InvoiceRequest {
    fn clone_for_tx(&self) -> Self {
        Self {
            invoice_number: self.invoice_number.clone(),
            invoice_date: self.invoice_date,
            lines: self.lines.clone(),
            notes: self.notes.clone(),
        }
    }
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(create_po)
        .service(get_po)
        .service(approve_po)
        .service(post_receipt)
        .service(post_invoice)
        .service(three_way_match);
}

/// Post the journal voucher for a goods receipt.
/// Debits Inventory (1100); credits GR/IR Clearing (1200). Account codes
/// come from the seeded chart of accounts; missing accounts surface as a
/// validation error so the misconfiguration is fixed at the seed layer.
async fn post_receipt_voucher(
    tx: &mut diesel_async::AsyncPgConnection,
    receipt: &GoodsReceipt,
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
    let gr_ir = fin_repo::find_account_by_code(tx, "1200")
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::internal("GL account 1200 (GR/IR Clearing) missing"))?;
    let seq = fin_repo::next_voucher_number(tx).await.map_err(ApiError::from)? + 1;
    let voucher_number = format!("JV-{:08}", seq);
    let voucher = fin_repo::insert_voucher(
        tx,
        NewJournalVoucher {
            voucher_number: &voucher_number,
            voucher_date: Utc::now().date_naive(),
            description: &format!("Goods receipt {}", receipt.receipt_number),
            source_doc_type: "GoodsReceipt",
            source_doc_id: receipt.id,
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
        "Inventory received",
    )
    .await?;
    crate::finance::insert_sealed_voucher_line(
        keyring,
        tx,
        voucher.id,
        2,
        gr_ir.id,
        Decimal::ZERO,
        amount,
        "Pending vendor invoice",
    )
    .await?;
    Ok(())
}
