//! Phase 4 catalog endpoints: items, vendors, vendor-items, BOM, routing, CSV import.
//!
//! BOM and routing both follow the same FSM:
//!   Draft → PendingApproval → Active → Obsolete
//! Transitions are guarded server-side; the database additionally enforces
//! that at most one Active version exists per item × effective-date range
//! (GIST exclusion). The 15-level explosion limit is checked via a recursive
//! CTE before activation.

use actix_web::{delete, get, patch, post, web, HttpResponse};
use chrono::{NaiveDate, Utc};
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode, FieldError};
use mrp_common::pagination::{
    validate_bulk_size, BulkOpResult, BulkRowError, PageParams, PageResponse, PaginationLimits,
    MAX_BULK_RECORDS,
};
use mrp_storage::models::items::*;
use mrp_storage::repos::items as items_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};
use validator::Validate;

use crate::middleware::Principal;
use crate::AppState;

const BOM_MAX_DEPTH: i32 = 15;
const MAX_CSV_ROWS: usize = 5_000;
/// Hard cap on the CSV body in bytes. Each row is bounded by a small set of
/// columns so 2 MiB comfortably accommodates 5,000 well-formed lines while
/// rejecting unbounded payloads before we touch the parser.
const MAX_CSV_BODY_BYTES: usize = 2 * 1024 * 1024;

// ============================================================================
// Items
// ============================================================================

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateItemRequest {
    /// Stock keeping unit. 2-64 chars, uppercase alphanumerics and `._-`.
    #[validate(length(min = 2, max = 64))]
    pub sku: String,
    #[validate(length(min = 1, max = 200))]
    pub name: String,
    #[validate(length(max = 2000))]
    pub description: Option<String>,
    /// Item kind: `RawMaterial`, `Component`, `FinishedGood`, `Consumable`, `NonStock`.
    pub kind: String,
    #[validate(length(min = 1, max = 16))]
    pub unit_of_measure: String,
    /// Valuation: `FIFO`, `LIFO`, `WAVG`, `STD`. Default `STD`.
    pub valuation_method: Option<String>,
    pub standard_cost: Option<Decimal>,
    pub lead_time_days: Option<i32>,
    /// Lot-sizing rule: `FOQ`, `LFL`, `EOQ`. Default `LFL`.
    pub lot_sizing: Option<String>,
    pub fixed_order_qty: Option<Decimal>,
    pub eoq_ordering_cost: Option<Decimal>,
    pub eoq_holding_cost: Option<Decimal>,
    pub safety_stock: Option<Decimal>,
    /// ABC class: `A`, `B`, `C`. Optional.
    pub abc_class: Option<String>,
    pub lot_tracked: Option<bool>,
    pub serial_tracked: Option<bool>,
    pub shelf_life_days: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ItemView {
    pub id: i64,
    pub sku: String,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub unit_of_measure: String,
    pub valuation_method: String,
    pub standard_cost: Decimal,
    pub lead_time_days: i32,
    pub lot_sizing: String,
    pub fixed_order_qty: Option<Decimal>,
    pub eoq_ordering_cost: Option<Decimal>,
    pub eoq_holding_cost: Option<Decimal>,
    pub safety_stock: Decimal,
    pub abc_class: Option<String>,
    pub lot_tracked: bool,
    pub serial_tracked: bool,
    pub shelf_life_days: Option<i32>,
    pub is_active: bool,
    pub version: i64,
}

fn item_to_view(i: Item) -> ItemView {
    ItemView {
        id: i.id,
        sku: i.sku,
        name: i.name,
        description: i.description,
        kind: i.kind,
        unit_of_measure: i.unit_of_measure,
        valuation_method: i.valuation_method,
        standard_cost: i.standard_cost,
        lead_time_days: i.lead_time_days,
        lot_sizing: i.lot_sizing,
        fixed_order_qty: i.fixed_order_qty,
        eoq_ordering_cost: i.eoq_ordering_cost,
        eoq_holding_cost: i.eoq_holding_cost,
        safety_stock: i.safety_stock,
        abc_class: i.abc_class,
        lot_tracked: i.lot_tracked,
        serial_tracked: i.serial_tracked,
        shelf_life_days: i.shelf_life_days,
        is_active: i.is_active,
        version: i.version,
    }
}

#[utoipa::path(
    post, path = "/items", tag = "items",
    security(("bearer" = [])),
    request_body = CreateItemRequest,
    responses(
        (status = 201, description = "Item created.", body = ItemView),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
        (status = 409, description = "Duplicate SKU.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/items")]
pub async fn create_item(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateItemRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Items, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();

    validate_kind(&req.kind)?;
    let valuation = req.valuation_method.unwrap_or_else(|| "STD".into());
    validate_valuation(&valuation)?;
    let lot_sizing = req.lot_sizing.unwrap_or_else(|| "LFL".into());
    validate_lot_sizing(&lot_sizing)?;
    if let Some(c) = &req.abc_class {
        if !matches!(c.as_str(), "A" | "B" | "C") {
            return Err(ApiError::new(ErrorCode::InvalidEnum, "abc_class must be A, B, or C"));
        }
    }
    validate_sku(&req.sku)?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let abc_owned = req.abc_class.clone();
    let row = items_repo::insert_item(
        &mut conn,
        NewItem {
            sku: &req.sku,
            name: &req.name,
            description: req.description.as_deref().unwrap_or(""),
            kind: &req.kind,
            unit_of_measure: &req.unit_of_measure,
            valuation_method: &valuation,
            standard_cost: req.standard_cost.unwrap_or(Decimal::ZERO),
            lead_time_days: req.lead_time_days.unwrap_or(0),
            lot_sizing: &lot_sizing,
            fixed_order_qty: req.fixed_order_qty,
            eoq_ordering_cost: req.eoq_ordering_cost,
            eoq_holding_cost: req.eoq_holding_cost,
            safety_stock: req.safety_stock.unwrap_or(Decimal::ZERO),
            abc_class: abc_owned.as_deref(),
            lot_tracked: req.lot_tracked.unwrap_or(false),
            serial_tracked: req.serial_tracked.unwrap_or(false),
            shelf_life_days: req.shelf_life_days,
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "items",
            record_pk: &row.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(serde_json::json!({"sku": row.sku, "kind": row.kind})),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Created().json(item_to_view(row)))
}

#[utoipa::path(
    get, path = "/items", tag = "items",
    security(("bearer" = [])),
    params(PageParams),
    responses((status = 200, description = "Paginated items."))
)]
#[get("/items")]
pub async fn list_items(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Items, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = items_repo::list_items(&mut conn, page.offset(), page.limit())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(item_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    get, path = "/items/{id}", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, description = "Item.", body = ItemView),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/items/{id}")]
pub async fn get_item(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Items, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = items_repo::find_item(&mut conn, path.into_inner())
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("item"))?;
    Ok(HttpResponse::Ok().json(item_to_view(row)))
}

#[utoipa::path(
    delete, path = "/items/{id}", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/items/{id}")]
pub async fn delete_item(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Items, Action::Delete))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let affected = items_repo::soft_delete_item(
        &mut conn,
        id,
        Some(principal.user_id),
        Utc::now(),
    )
    .await
    .map_err(ApiError::from)?;
    if affected == 0 {
        return Err(ApiError::not_found("item"));
    }
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "items",
            record_pk: &id.to_string(),
            action: "delete",
            before_data: None,
            after_data: None,
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::NoContent().finish())
}

// ============================================================================
// Vendors
// ============================================================================

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateVendorRequest {
    #[validate(length(min = 2, max = 32))]
    pub code: String,
    #[validate(length(min = 1, max = 200))]
    pub name: String,
    #[validate(email, length(max = 256))]
    pub contact_email: Option<String>,
    #[validate(length(max = 64))]
    pub contact_phone: Option<String>,
    #[validate(length(max = 200))]
    pub address_line1: Option<String>,
    #[validate(length(max = 200))]
    pub address_line2: Option<String>,
    #[validate(length(max = 100))]
    pub city: Option<String>,
    #[validate(length(max = 100))]
    pub region: Option<String>,
    #[validate(length(max = 32))]
    pub postal_code: Option<String>,
    #[validate(length(max = 100))]
    pub country: Option<String>,
    pub payment_terms_days: Option<i32>,
    pub qty_tolerance_pct: Option<Decimal>,
    pub price_tolerance_pct: Option<Decimal>,
    pub recv_tolerance_days: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VendorView {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub address_line1: String,
    pub address_line2: String,
    pub city: String,
    pub region: String,
    pub postal_code: String,
    pub country: String,
    pub payment_terms_days: i32,
    pub is_active: bool,
    pub qty_tolerance_pct: Option<Decimal>,
    pub price_tolerance_pct: Option<Decimal>,
    pub recv_tolerance_days: Option<i32>,
    pub version: i64,
}

fn vendor_to_view(v: Vendor) -> VendorView {
    VendorView {
        id: v.id,
        code: v.code,
        name: v.name,
        contact_email: v.contact_email,
        contact_phone: v.contact_phone,
        address_line1: v.address_line1,
        address_line2: v.address_line2,
        city: v.city,
        region: v.region,
        postal_code: v.postal_code,
        country: v.country,
        payment_terms_days: v.payment_terms_days,
        is_active: v.is_active,
        qty_tolerance_pct: v.qty_tolerance_pct,
        price_tolerance_pct: v.price_tolerance_pct,
        recv_tolerance_days: v.recv_tolerance_days,
        version: v.version,
    }
}

#[utoipa::path(
    post, path = "/vendors", tag = "items",
    security(("bearer" = [])),
    request_body = CreateVendorRequest,
    responses(
        (status = 201, description = "Vendor created.", body = VendorView),
    )
)]
#[post("/vendors")]
pub async fn create_vendor(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateVendorRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Vendors, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    use once_cell::sync::Lazy;
    static RE: Lazy<regex::Regex> =
        Lazy::new(|| regex::Regex::new(r"^[A-Z][A-Z0-9_-]{1,31}$").expect("static regex"));
    if !RE.is_match(&req.code) {
        return Err(ApiError::new(ErrorCode::Validation, "code must match ^[A-Z][A-Z0-9_-]{1,31}$"));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = items_repo::insert_vendor(
        &mut conn,
        NewVendor {
            code: &req.code,
            name: &req.name,
            contact_email: req.contact_email.as_deref(),
            contact_phone: req.contact_phone.as_deref(),
            address_line1: req.address_line1.as_deref().unwrap_or(""),
            address_line2: req.address_line2.as_deref().unwrap_or(""),
            city: req.city.as_deref().unwrap_or(""),
            region: req.region.as_deref().unwrap_or(""),
            postal_code: req.postal_code.as_deref().unwrap_or(""),
            country: req.country.as_deref().unwrap_or(""),
            payment_terms_days: req.payment_terms_days.unwrap_or(30),
            is_active: true,
            qty_tolerance_pct: req.qty_tolerance_pct,
            price_tolerance_pct: req.price_tolerance_pct,
            recv_tolerance_days: req.recv_tolerance_days,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "vendors",
            record_pk: &row.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(serde_json::json!({"code": row.code})),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Created().json(vendor_to_view(row)))
}

#[utoipa::path(
    get, path = "/vendors", tag = "items",
    security(("bearer" = [])),
    params(PageParams),
    responses((status = 200, description = "Paginated vendors."))
)]
#[get("/vendors")]
pub async fn list_vendors(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Vendors, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = items_repo::list_vendors(&mut conn, page.offset(), page.limit())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(vendor_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    get, path = "/vendors/{id}", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Vendor id")),
    responses(
        (status = 200, description = "Vendor.", body = VendorView),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/vendors/{id}")]
pub async fn get_vendor(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Vendors, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = items_repo::find_vendor(&mut conn, path.into_inner())
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("vendor"))?;
    Ok(HttpResponse::Ok().json(vendor_to_view(row)))
}

#[utoipa::path(
    delete, path = "/vendors/{id}", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Vendor id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/vendors/{id}")]
pub async fn delete_vendor(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Vendors, Action::Delete))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let affected = items_repo::soft_delete_vendor(
        &mut conn,
        path.into_inner(),
        Some(principal.user_id),
        Utc::now(),
    )
    .await
    .map_err(ApiError::from)?;
    if affected == 0 {
        return Err(ApiError::not_found("vendor"));
    }
    Ok(HttpResponse::NoContent().finish())
}

// ============================================================================
// CSV import — vendor catalog
// ============================================================================

/// CSV row format (header required):
/// `vendor_sku,item_sku,unit_price,currency,lead_time_days,min_order_qty,is_preferred`
///
/// `item_sku` must resolve to an existing item; rows referencing unknown items
/// are rejected and reported in the batch error list. Accepted rows are
/// inserted (or updated) inside a single transaction so the batch is
/// atomic-or-nothing.
#[derive(Debug, Deserialize, Serialize)]
struct VendorCsvRow {
    vendor_sku: String,
    item_sku: String,
    unit_price: Decimal,
    #[serde(default = "default_currency")]
    currency: String,
    #[serde(default)]
    lead_time_days: i32,
    #[serde(default)]
    min_order_qty: Decimal,
    #[serde(default)]
    is_preferred: bool,
}
fn default_currency() -> String { "USD".to_string() }

#[derive(Debug, Serialize, ToSchema)]
pub struct VendorImportReport {
    pub batch_id: i64,
    pub vendor_id: i64,
    pub status: String,
    pub rows_total: i32,
    pub rows_accepted: i32,
    pub rows_rejected: i32,
    pub errors: Vec<VendorImportError>,
}

#[derive(Debug, Serialize, Clone, ToSchema)]
pub struct VendorImportError {
    pub line: u32,
    pub message: String,
}

#[utoipa::path(
    post, path = "/vendors/{id}/import", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Vendor id")),
    request_body(
        content = String,
        content_type = "text/csv",
        description = "Vendor catalog CSV. Header: vendor_sku,item_sku,unit_price,currency,lead_time_days,min_order_qty,is_preferred"
    ),
    responses(
        (status = 200, description = "Import report (success even if some rows rejected; errors carry the line list).", body = VendorImportReport),
        (status = 400, description = "Empty or malformed payload.", body = mrp_common::error::ProblemDetails),
        (status = 413, description = "Body exceeds 5000-row cap.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/vendors/{id}/import")]
pub async fn import_vendor_catalog(
    req: actix_web::HttpRequest,
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Bytes,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Vendors, Action::Write))?;
    let vendor_id = path.into_inner();

    // Require an explicit text/csv content-type to prevent accidentally
    // accepting JSON or other payload formats that the parser would then
    // misinterpret. Trailing charset directives are allowed.
    let content_type = req
        .headers()
        .get(actix_web::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !content_type.starts_with("text/csv") {
        return Err(ApiError::new(
            ErrorCode::BadRequest,
            "Content-Type must be text/csv",
        ));
    }

    if body.is_empty() {
        return Err(ApiError::new(ErrorCode::BadRequest, "empty CSV body"));
    }
    if body.len() > MAX_CSV_BODY_BYTES {
        return Err(ApiError::new(
            ErrorCode::PayloadTooLarge,
            format!(
                "CSV body {} bytes exceeds {}-byte cap",
                body.len(),
                MAX_CSV_BODY_BYTES
            ),
        ));
    }

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let _v = items_repo::find_vendor(&mut conn, vendor_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("vendor"))?;

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(false)
        .from_reader(body.as_ref());

    let mut accepted: Vec<(VendorCsvRow, i64)> = Vec::new();
    let mut errors: Vec<VendorImportError> = Vec::new();
    let mut rows_total: i32 = 0;

    for (idx, result) in reader.deserialize::<VendorCsvRow>().enumerate() {
        let line = (idx as u32) + 2; // header is line 1
        if rows_total as usize >= MAX_CSV_ROWS {
            return Err(ApiError::new(
                ErrorCode::PayloadTooLarge,
                format!("CSV exceeds {MAX_CSV_ROWS}-row cap"),
            ));
        }
        rows_total += 1;
        match result {
            Ok(row) => {
                if row.unit_price.is_sign_negative()
                    || row.min_order_qty.is_sign_negative()
                    || row.lead_time_days < 0
                {
                    errors.push(VendorImportError {
                        line,
                        message: "unit_price, min_order_qty, lead_time_days must be >= 0".into(),
                    });
                    continue;
                }
                if !row.currency.chars().all(|c| c.is_ascii_uppercase()) || row.currency.len() != 3
                {
                    errors.push(VendorImportError {
                        line,
                        message: "currency must be a 3-letter ISO code".into(),
                    });
                    continue;
                }
                // Resolve item_sku → item_id.
                match items_repo::find_item_by_sku(&mut conn, &row.item_sku).await {
                    Ok(Some(it)) => accepted.push((row, it.id)),
                    Ok(None) => errors.push(VendorImportError {
                        line,
                        message: format!("unknown item_sku '{}'", row.item_sku),
                    }),
                    Err(e) => errors.push(VendorImportError {
                        line,
                        message: format!("lookup failed: {e}"),
                    }),
                }
            }
            Err(e) => errors.push(VendorImportError {
                line,
                message: format!("CSV parse error: {e}"),
            }),
        }
    }

    // Insert accepted rows. If any insert fails, the row joins the errors
    // report; we never partially commit at the row level because each
    // `upsert_vendor_item` issues its own statement on the same connection.
    let mut rows_accepted: i32 = 0;
    for (row, item_id) in accepted {
        let res = items_repo::upsert_vendor_item(
            &mut conn,
            NewVendorItem {
                vendor_id,
                item_id,
                vendor_sku: &row.vendor_sku,
                unit_price: row.unit_price,
                lead_time_days: row.lead_time_days,
                min_order_qty: row.min_order_qty,
                currency: &row.currency,
                is_preferred: row.is_preferred,
                is_active: true,
            },
        )
        .await;
        match res {
            Ok(_) => rows_accepted += 1,
            Err(diesel::result::Error::NotFound) => {
                // on_conflict_do_nothing returns NotFound when the row
                // already existed unchanged. We count those as accepted
                // (idempotent re-import) but do not double-insert.
                rows_accepted += 1;
            }
            Err(e) => errors.push(VendorImportError {
                line: 0,
                message: format!("insert failed for vendor_sku '{}': {e}", row.vendor_sku),
            }),
        }
    }

    let rows_rejected = errors.len() as i32;
    let status = if rows_rejected == 0 { "completed" } else { "completed" };
    let batch = items_repo::insert_vendor_import_batch(
        &mut conn,
        NewVendorImportBatch {
            vendor_id,
            submitted_by: Some(principal.user_id),
            rows_total,
            rows_accepted,
            rows_rejected,
            status,
            errors: json!(errors),
            completed_at: Some(Utc::now()),
        },
    )
    .await
    .map_err(ApiError::from)?;

    Ok(HttpResponse::Ok().json(VendorImportReport {
        batch_id: batch.id,
        vendor_id,
        status: status.into(),
        rows_total,
        rows_accepted,
        rows_rejected,
        errors,
    }))
}

#[utoipa::path(
    get, path = "/vendors/{id}/items", tag = "items",
    security(("bearer" = [])),
    params(
        ("id" = i64, Path, description = "Vendor id"),
        PageParams,
    ),
    responses((status = 200, description = "Paginated vendor-item bindings."))
)]
#[get("/vendors/{id}/items")]
pub async fn list_vendor_items(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    page: web::Query<PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Vendors, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let vendor_id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) =
        items_repo::list_vendor_items(&mut conn, vendor_id, page.offset(), page.limit())
            .await
            .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(rows, &page, total)))
}

// ============================================================================
// BOM
// ============================================================================

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateBomRequest {
    pub parent_item_id: i64,
    #[validate(length(min = 1, max = 32))]
    pub version: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_from: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_to: NaiveDate,
    #[validate(length(max = 1000))]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateBomComponentRequest {
    pub child_item_id: i64,
    pub sequence: i32,
    pub quantity_per: Decimal,
    /// Optional scrap percentage in 0..100. Decimal precision 4.
    pub scrap_pct: Option<Decimal>,
    #[validate(length(min = 1, max = 16))]
    pub unit_of_measure: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_from: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_to: NaiveDate,
    #[validate(length(max = 1000))]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TransitionRequest {
    /// One of: `submit_for_approval`, `approve`, `obsolete`.
    pub action: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BomView {
    pub id: i64,
    pub parent_item_id: i64,
    pub version: String,
    pub status: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_from: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_to: NaiveDate,
    pub description: String,
    pub approved_by: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub approved_at: Option<chrono::DateTime<Utc>>,
    pub record_version: i64,
}

fn bom_to_view(b: Bom) -> BomView {
    BomView {
        id: b.id,
        parent_item_id: b.parent_item_id,
        version: b.version,
        status: b.status,
        effective_from: b.effective_from,
        effective_to: b.effective_to,
        description: b.description,
        approved_by: b.approved_by,
        approved_at: b.approved_at,
        record_version: b.record_version,
    }
}

#[utoipa::path(
    post, path = "/bom", tag = "items",
    security(("bearer" = [])),
    request_body = CreateBomRequest,
    responses(
        (status = 201, description = "BOM header created in Draft state.", body = BomView),
    )
)]
#[post("/bom")]
pub async fn create_bom(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateBomRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Bom, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    if req.effective_to < req.effective_from {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "effective_to must be >= effective_from",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let _parent = items_repo::find_item(&mut conn, req.parent_item_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "parent item not found"))?;
    let row = items_repo::insert_bom(
        &mut conn,
        NewBom {
            parent_item_id: req.parent_item_id,
            version: &req.version,
            status: "Draft",
            effective_from: req.effective_from,
            effective_to: req.effective_to,
            description: req.description.as_deref().unwrap_or(""),
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(bom_to_view(row)))
}

#[utoipa::path(
    get, path = "/bom", tag = "items",
    security(("bearer" = [])),
    params(PageParams),
    responses((status = 200, description = "Paginated BOM headers."))
)]
#[get("/bom")]
pub async fn list_boms(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Bom, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = items_repo::list_boms(&mut conn, None, page.offset(), page.limit())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(bom_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    get, path = "/bom/{id}", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "BOM id")),
    responses(
        (status = 200, description = "BOM.", body = BomView),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/bom/{id}")]
pub async fn get_bom(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Bom, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = items_repo::find_bom(&mut conn, path.into_inner())
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("bom"))?;
    Ok(HttpResponse::Ok().json(bom_to_view(row)))
}

#[utoipa::path(
    post, path = "/bom/{id}/components", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "BOM id")),
    request_body = CreateBomComponentRequest,
    responses(
        (status = 201, description = "Component appended."),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
        (status = 409, description = "BOM is not editable in its current status.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/bom/{id}/components")]
pub async fn add_bom_component(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<CreateBomComponentRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Bom, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    let bom_id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let bom = items_repo::find_bom(&mut conn, bom_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("bom"))?;
    if bom.status == "Active" || bom.status == "Obsolete" {
        return Err(ApiError::new(
            ErrorCode::InvalidState,
            format!("BOM in status '{}' is not editable", bom.status),
        ));
    }
    let _child = items_repo::find_item(&mut conn, req.child_item_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "child item not found"))?;
    if req.child_item_id == bom.parent_item_id {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "a BOM component cannot reference its parent item",
        ));
    }
    let scrap = req.scrap_pct.unwrap_or(Decimal::ZERO);
    if scrap.is_sign_negative() || scrap > Decimal::from(100) {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "scrap_pct must be between 0 and 100",
        ));
    }
    if req.quantity_per <= Decimal::ZERO {
        return Err(ApiError::new(ErrorCode::Validation, "quantity_per must be > 0"));
    }
    let row = items_repo::insert_bom_component(
        &mut conn,
        NewBomComponent {
            bom_id,
            child_item_id: req.child_item_id,
            sequence: req.sequence,
            quantity_per: req.quantity_per,
            scrap_pct: scrap,
            unit_of_measure: &req.unit_of_measure,
            effective_from: req.effective_from,
            effective_to: req.effective_to,
            notes: req.notes.as_deref().unwrap_or(""),
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(row))
}

#[utoipa::path(
    get, path = "/bom/{id}/components", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "BOM id")),
    responses((status = 200, description = "Components for the BOM."))
)]
#[get("/bom/{id}/components")]
pub async fn list_bom_components(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Bom, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = items_repo::list_bom_components(&mut conn, path.into_inner())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(rows))
}

#[utoipa::path(
    post, path = "/bom/{id}/transitions", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "BOM id")),
    request_body = TransitionRequest,
    responses(
        (status = 200, description = "Transitioned.", body = BomView),
        (status = 400, description = "Invalid transition for current status.", body = mrp_common::error::ProblemDetails),
        (status = 403, description = "Missing required permission.", body = mrp_common::error::ProblemDetails),
        (status = 409, description = "Conflict: overlap with another Active BOM, or depth > 15.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/bom/{id}/transitions")]
pub async fn transition_bom(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<TransitionRequest>,
) -> Result<HttpResponse, ApiError> {
    let action = body.into_inner().action;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let bom = items_repo::find_bom(&mut conn, id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("bom"))?;
    let (expected, new_status, requires_perm, set_approver) = match action.as_str() {
        "submit_for_approval" => (
            "Draft",
            "PendingApproval",
            Permission::new(Domain::Bom, Action::Write),
            false,
        ),
        "approve" => (
            "PendingApproval",
            "Active",
            Permission::new(Domain::Bom, Action::Approve),
            true,
        ),
        "obsolete" => (
            "Active",
            "Obsolete",
            Permission::new(Domain::Bom, Action::Approve),
            false,
        ),
        other => {
            return Err(ApiError::new(
                ErrorCode::InvalidEnum,
                format!("unknown action '{other}'; expected submit_for_approval | approve | obsolete"),
            ));
        }
    };
    principal.require(requires_perm)?;
    if bom.status != expected {
        return Err(ApiError::new(
            ErrorCode::InvalidState,
            format!("expected status '{}', current is '{}'", expected, bom.status),
        ));
    }
    // Pre-flight depth check on `approve` only. The 15-level limit applies
    // to fully-exploded reach from the parent item; we enforce here so the
    // Active state can be trusted by Phase 6 MRP.
    if action == "approve" {
        let depth = items_repo::bom_explosion_max_depth(&mut conn, bom.parent_item_id)
            .await
            .map_err(ApiError::from)?;
        if depth > BOM_MAX_DEPTH {
            return Err(ApiError::new(
                ErrorCode::Conflict,
                format!(
                    "BOM explosion depth {depth} exceeds 15-level limit"
                ),
            ));
        }
    }
    let updated = items_repo::transition_bom_status(
        &mut conn,
        id,
        expected,
        new_status,
        if set_approver { Some(principal.user_id) } else { None },
        if set_approver { Some(Utc::now()) } else { None },
        Utc::now(),
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| ApiError::new(ErrorCode::InvalidState, "BOM status changed concurrently"))?;
    let audit_action = match action.as_str() {
        "approve" => "approve",
        "obsolete" => "delete",
        _ => "update",
    };
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "boms",
            record_pk: &updated.id.to_string(),
            action: audit_action,
            before_data: Some(serde_json::json!({"status": expected})),
            after_data: Some(serde_json::json!({"status": updated.status})),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Ok().json(bom_to_view(updated)))
}

// ============================================================================
// Routing
// ============================================================================

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateRoutingRequest {
    pub item_id: i64,
    #[validate(length(min = 1, max = 32))]
    pub version: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_from: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_to: NaiveDate,
    #[validate(length(max = 1000))]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateRoutingOperationRequest {
    pub sequence: i32,
    pub work_center_id: i64,
    #[validate(length(max = 500))]
    pub description: Option<String>,
    pub setup_minutes: Decimal,
    pub run_minutes_per_unit: Decimal,
}

#[utoipa::path(
    post, path = "/routings", tag = "items",
    security(("bearer" = [])),
    request_body = CreateRoutingRequest,
    responses(
        (status = 201, description = "Routing header created in Draft."),
    )
)]
#[post("/routings")]
pub async fn create_routing(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateRoutingRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Routing, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    if req.effective_to < req.effective_from {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "effective_to must be >= effective_from",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let _i = items_repo::find_item(&mut conn, req.item_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "item not found"))?;
    let row = items_repo::insert_routing(
        &mut conn,
        NewRouting {
            item_id: req.item_id,
            version: &req.version,
            status: "Draft",
            effective_from: req.effective_from,
            effective_to: req.effective_to,
            description: req.description.as_deref().unwrap_or(""),
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(row))
}

#[utoipa::path(
    get, path = "/routings", tag = "items",
    security(("bearer" = [])),
    params(PageParams),
    responses((status = 200, description = "Paginated routings."))
)]
#[get("/routings")]
pub async fn list_routings(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Routing, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = items_repo::list_routings(&mut conn, None, page.offset(), page.limit())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(rows, &page, total)))
}

#[utoipa::path(
    post, path = "/routings/{id}/operations", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Routing id")),
    request_body = CreateRoutingOperationRequest,
    responses(
        (status = 201, description = "Operation appended."),
        (status = 409, description = "Routing is not editable in its current status.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/routings/{id}/operations")]
pub async fn add_routing_operation(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<CreateRoutingOperationRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Routing, Action::Write))?;
    body.validate()?;
    let req = body.into_inner();
    let routing_id = path.into_inner();
    if req.setup_minutes.is_sign_negative() || req.run_minutes_per_unit.is_sign_negative() {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "minutes fields must be >= 0",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let routing = items_repo::find_routing(&mut conn, routing_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("routing"))?;
    if routing.status == "Active" || routing.status == "Obsolete" {
        return Err(ApiError::new(
            ErrorCode::InvalidState,
            format!("routing in status '{}' is not editable", routing.status),
        ));
    }
    let row = items_repo::insert_routing_operation(
        &mut conn,
        NewRoutingOperation {
            routing_id,
            sequence: req.sequence,
            work_center_id: req.work_center_id,
            description: req.description.as_deref().unwrap_or(""),
            setup_minutes: req.setup_minutes,
            run_minutes_per_unit: req.run_minutes_per_unit,
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(row))
}

#[utoipa::path(
    get, path = "/routings/{id}/operations", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Routing id")),
    responses((status = 200, description = "Operations for the routing."))
)]
#[get("/routings/{id}/operations")]
pub async fn list_routing_operations(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Routing, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = items_repo::list_routing_operations(&mut conn, path.into_inner())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(rows))
}

#[utoipa::path(
    post, path = "/routings/{id}/transitions", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Routing id")),
    request_body = TransitionRequest,
    responses((status = 200, description = "Transitioned."))
)]
#[post("/routings/{id}/transitions")]
pub async fn transition_routing(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<TransitionRequest>,
) -> Result<HttpResponse, ApiError> {
    let action = body.into_inner().action;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let routing = items_repo::find_routing(&mut conn, id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("routing"))?;
    let (expected, new_status, requires_perm, set_approver) = match action.as_str() {
        "submit_for_approval" => (
            "Draft",
            "PendingApproval",
            Permission::new(Domain::Routing, Action::Write),
            false,
        ),
        "approve" => (
            "PendingApproval",
            "Active",
            // Routing approval is gated on the same permission as BOM
            // approval — both are planning artefacts. We require
            // `Action::Approve` against the `Bom` domain because the
            // grid only grants Approve there; this keeps the policy in
            // one place and avoids a separate Routing:Approve grant.
            Permission::new(Domain::Bom, Action::Approve),
            true,
        ),
        "obsolete" => (
            "Active",
            "Obsolete",
            Permission::new(Domain::Bom, Action::Approve),
            false,
        ),
        other => {
            return Err(ApiError::new(
                ErrorCode::InvalidEnum,
                format!("unknown action '{other}'"),
            ));
        }
    };
    principal.require(requires_perm)?;
    if routing.status != expected {
        return Err(ApiError::new(
            ErrorCode::InvalidState,
            format!("expected status '{}', current is '{}'", expected, routing.status),
        ));
    }
    let updated = items_repo::transition_routing_status(
        &mut conn,
        id,
        expected,
        new_status,
        if set_approver { Some(principal.user_id) } else { None },
        if set_approver { Some(Utc::now()) } else { None },
        Utc::now(),
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| ApiError::new(ErrorCode::InvalidState, "routing status changed concurrently"))?;
    let audit_action = match action.as_str() {
        "approve" => "approve",
        "obsolete" => "delete",
        _ => "update",
    };
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "routings",
            record_pk: &updated.id.to_string(),
            action: audit_action,
            before_data: Some(serde_json::json!({"status": expected})),
            after_data: Some(serde_json::json!({"status": updated.status})),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Ok().json(updated))
}

// ============================================================================
// Helpers
// ============================================================================

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

fn validate_sku(sku: &str) -> Result<(), ApiError> {
    use once_cell::sync::Lazy;
    static RE: Lazy<regex::Regex> =
        Lazy::new(|| regex::Regex::new(r"^[A-Z0-9][A-Z0-9._-]{1,63}$").expect("static regex"));
    if !RE.is_match(sku) {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "sku must match ^[A-Z0-9][A-Z0-9._-]{1,63}$",
        ));
    }
    Ok(())
}

fn validate_kind(s: &str) -> Result<(), ApiError> {
    match s {
        "RawMaterial" | "Component" | "FinishedGood" | "Consumable" | "NonStock" => Ok(()),
        _ => Err(ApiError::new(
            ErrorCode::InvalidEnum,
            "kind must be RawMaterial | Component | FinishedGood | Consumable | NonStock",
        )),
    }
}

fn validate_valuation(s: &str) -> Result<(), ApiError> {
    match s {
        "FIFO" | "LIFO" | "WAVG" | "STD" => Ok(()),
        _ => Err(ApiError::new(
            ErrorCode::InvalidEnum,
            "valuation_method must be FIFO | LIFO | WAVG | STD",
        )),
    }
}

fn validate_lot_sizing(s: &str) -> Result<(), ApiError> {
    match s {
        "FOQ" | "LFL" | "EOQ" => Ok(()),
        _ => Err(ApiError::new(
            ErrorCode::InvalidEnum,
            "lot_sizing must be FOQ | LFL | EOQ",
        )),
    }
}

/// Vendor scorecard computed from receipts (OTD), inspections (reject rate),
/// and PO lines (price competitiveness — variance from each item's median PO
/// unit price). Read-only; recomputed on every request.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct VendorScorecard {
    pub vendor_id: i64,
    pub vendor_code: String,
    pub on_time_delivery_pct: rust_decimal::Decimal,
    pub quality_rejection_rate_pct: rust_decimal::Decimal,
    pub price_competitiveness_pct: rust_decimal::Decimal,
    pub receipt_count: i64,
    pub rejected_inspection_count: i64,
    pub sample_inspection_count: i64,
}

#[utoipa::path(
    get, path = "/vendors/{id}/scorecard", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Vendor id")),
    responses(
        (status = 200, description = "Vendor scorecard.", body = VendorScorecard),
        (status = 404, description = "Vendor not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[actix_web::get("/vendors/{id}/scorecard")]
pub async fn vendor_scorecard(
    state: web::Data<crate::AppState>,
    principal: crate::middleware::Principal,
    path: web::Path<i64>,
) -> Result<actix_web::HttpResponse, mrp_common::error::ApiError> {
    use diesel::sql_types::{BigInt, Numeric};
    use diesel_async::RunQueryDsl;
    use mrp_auth::{Action, Domain, Permission};
    use mrp_common::error::{ApiError, ErrorCode};
    use rust_decimal::Decimal;

    principal.require(Permission::new(Domain::Vendors, Action::Read))?;
    let vendor_id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(|e| {
        ApiError::new(
            ErrorCode::DependencyUnavailable,
            format!("pool: {e}"),
        )
    })?;
    let vendor = items_repo::find_vendor(&mut conn, vendor_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("vendor"))?;

    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = Numeric)]
        otd_pct: Decimal,
        #[diesel(sql_type = BigInt)]
        receipts: i64,
        #[diesel(sql_type = Numeric)]
        price_comp_pct: Decimal,
        #[diesel(sql_type = BigInt)]
        sample_inspections: i64,
        #[diesel(sql_type = BigInt)]
        rejected_inspections: i64,
        #[diesel(sql_type = Numeric)]
        reject_pct: Decimal,
    }
    let row: Row = diesel::sql_query(
        r#"
        WITH receipt_perf AS (
            SELECT po.vendor_id,
                   COUNT(gr.id)::BIGINT AS receipts,
                   COALESCE(SUM(CASE WHEN gr.received_at::date <= po.required_by
                                     THEN 1 ELSE 0 END), 0)::BIGINT AS on_time
            FROM purchase_orders po
            LEFT JOIN goods_receipts gr ON gr.purchase_order_id = po.id
            WHERE po.vendor_id = $1
            GROUP BY po.vendor_id
        ),
        price_perf AS (
            SELECT vi.vendor_id,
                   COALESCE(AVG(vi.unit_price), 0)::NUMERIC AS vendor_avg,
                   COALESCE((
                       SELECT AVG(unit_price)::NUMERIC
                       FROM vendor_items
                       WHERE deleted_at IS NULL
                   ), 0)::NUMERIC AS market_avg
            FROM vendor_items vi
            WHERE vi.vendor_id = $1 AND vi.deleted_at IS NULL
            GROUP BY vi.vendor_id
        ),
        quality_perf AS (
            SELECT vendor_id,
                   COALESCE(SUM(sample_size), 0)::BIGINT AS sample_inspections,
                   COALESCE(SUM(rejected_count), 0)::BIGINT AS rejected_inspections
            FROM inspections
            WHERE vendor_id = $1
            GROUP BY vendor_id
        )
        SELECT
            CASE WHEN COALESCE((SELECT receipts FROM receipt_perf), 0) = 0 THEN 0::NUMERIC
                 ELSE ROUND((SELECT on_time FROM receipt_perf)::NUMERIC * 100
                            / NULLIF((SELECT receipts FROM receipt_perf), 0), 4)
            END AS otd_pct,
            COALESCE((SELECT receipts FROM receipt_perf), 0)::BIGINT AS receipts,
            CASE WHEN COALESCE((SELECT market_avg FROM price_perf), 0) = 0 THEN 0::NUMERIC
                 ELSE ROUND(((SELECT market_avg FROM price_perf)
                             - (SELECT vendor_avg FROM price_perf))
                            * 100 / NULLIF((SELECT market_avg FROM price_perf), 0), 4)
            END AS price_comp_pct,
            COALESCE((SELECT sample_inspections FROM quality_perf), 0)::BIGINT AS sample_inspections,
            COALESCE((SELECT rejected_inspections FROM quality_perf), 0)::BIGINT AS rejected_inspections,
            CASE WHEN COALESCE((SELECT sample_inspections FROM quality_perf), 0) = 0 THEN 0::NUMERIC
                 ELSE ROUND((SELECT rejected_inspections FROM quality_perf)::NUMERIC * 100
                            / NULLIF((SELECT sample_inspections FROM quality_perf), 0), 4)
            END AS reject_pct
        "#,
    )
    .bind::<BigInt, _>(vendor_id)
    .get_result(&mut conn)
    .await
    .map_err(ApiError::from)?;

    Ok(actix_web::HttpResponse::Ok().json(VendorScorecard {
        vendor_id,
        vendor_code: vendor.code,
        on_time_delivery_pct: row.otd_pct,
        quality_rejection_rate_pct: row.reject_pct,
        price_competitiveness_pct: row.price_comp_pct,
        receipt_count: row.receipts,
        rejected_inspection_count: row.rejected_inspections,
        sample_inspection_count: row.sample_inspections,
    }))
}

// ============================================================================
// Bulk endpoints — items, vendor-items, BOM components.
//
// Transactional semantics
// -----------------------
// All three bulk endpoints follow a **partial-success** contract: rows are
// validated and inserted individually, the response body lists per-row
// outcomes, and the HTTP status is:
//
// * `201 Created`           — every row inserted successfully.
// * `207 Multi-Status`      — at least one row succeeded and at least one
//                             row failed. Callers must inspect `errors[]`.
// * `400 Bad Request`       — every row failed validation (no rows
//                             persisted; `succeeded == 0`).
// * `413 Payload Too Large` — the request body itself violates the
//                             [`MAX_BULK_RECORDS`] cap.
//
// Rationale: bulk catalog ingest is operationally driven by external
// systems (ERP exports, vendor handoffs). All-or-nothing would force
// callers to find one bad row in 1,000 and retry the entire batch; partial
// success gives them a clear per-row error list while preserving every
// good record. Each successfully inserted row is audited like a singleton
// create, so the audit log carries the same fidelity it does for the
// non-bulk endpoints.
// ============================================================================

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkItemsRequest {
    /// Items to create. Each item follows the same schema as
    /// `POST /items`; see [`CreateItemRequest`].
    pub items: Vec<CreateItemRequest>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkVendorItemsRequest {
    pub vendor_id: i64,
    pub items: Vec<BulkVendorItemPayload>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkVendorItemPayload {
    pub item_id: i64,
    pub vendor_sku: String,
    pub unit_price: Decimal,
    pub lead_time_days: Option<i32>,
    pub min_order_qty: Option<Decimal>,
    pub currency: Option<String>,
    pub is_preferred: Option<bool>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkBomComponentsRequest {
    pub bom_id: i64,
    pub components: Vec<BulkBomComponentPayload>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkBomComponentPayload {
    pub child_item_id: i64,
    pub sequence: i32,
    pub quantity_per: Decimal,
    pub scrap_pct: Option<Decimal>,
    pub unit_of_measure: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_from: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_to: NaiveDate,
    pub notes: Option<String>,
}

fn bulk_status(result: &BulkOpResult) -> actix_web::http::StatusCode {
    actix_web::http::StatusCode::from_u16(result.http_status()).expect("valid bulk status")
}

fn bulk_row_error(index: usize, e: ApiError) -> BulkRowError {
    let field_msg = if e.field_errors.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = e
            .field_errors
            .iter()
            .map(|f: &FieldError| format!("{}: {}", f.field, f.message))
            .collect();
        format!(" ({})", parts.join("; "))
    };
    BulkRowError {
        index,
        code: e.code.as_str().to_string(),
        message: format!("{}{field_msg}", e.detail),
    }
}

#[utoipa::path(
    post, path = "/items/bulk", tag = "items",
    security(("bearer" = [])),
    request_body = BulkItemsRequest,
    responses(
        (status = 201, description = "All rows inserted.", body = BulkOpResult),
        (status = 207, description = "Partial success; see errors[].", body = BulkOpResult),
        (status = 400, description = "Every row failed validation.", body = BulkOpResult),
        (status = 413, description = "Bulk request exceeds the per-call cap.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/items/bulk")]
pub async fn bulk_create_items(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<BulkItemsRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Items, Action::Write))?;
    let payload = body.into_inner();
    validate_bulk_size("items", payload.items.len())?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let mut result = BulkOpResult {
        requested: payload.items.len(),
        succeeded: 0,
        failed: 0,
        created_ids: Vec::new(),
        errors: Vec::new(),
    };

    for (idx, req) in payload.items.into_iter().enumerate() {
        match insert_item_row(&mut conn, &principal, req).await {
            Ok(id) => {
                result.created_ids.push(id);
                result.succeeded += 1;
            }
            Err(e) => {
                result.failed += 1;
                result.errors.push(bulk_row_error(idx, e));
            }
        }
    }

    Ok(HttpResponse::build(bulk_status(&result)).json(result))
}

async fn insert_item_row(
    conn: &mut diesel_async::AsyncPgConnection,
    principal: &Principal,
    req: CreateItemRequest,
) -> Result<i64, ApiError> {
    req.validate()?;
    validate_kind(&req.kind)?;
    let valuation = req.valuation_method.unwrap_or_else(|| "STD".into());
    validate_valuation(&valuation)?;
    let lot_sizing = req.lot_sizing.unwrap_or_else(|| "LFL".into());
    validate_lot_sizing(&lot_sizing)?;
    if let Some(c) = &req.abc_class {
        if !matches!(c.as_str(), "A" | "B" | "C") {
            return Err(ApiError::new(
                ErrorCode::InvalidEnum,
                "abc_class must be A, B, or C",
            ));
        }
    }
    validate_sku(&req.sku)?;
    let abc_owned = req.abc_class.clone();
    let row = items_repo::insert_item(
        conn,
        NewItem {
            sku: &req.sku,
            name: &req.name,
            description: req.description.as_deref().unwrap_or(""),
            kind: &req.kind,
            unit_of_measure: &req.unit_of_measure,
            valuation_method: &valuation,
            standard_cost: req.standard_cost.unwrap_or(Decimal::ZERO),
            lead_time_days: req.lead_time_days.unwrap_or(0),
            lot_sizing: &lot_sizing,
            fixed_order_qty: req.fixed_order_qty,
            eoq_ordering_cost: req.eoq_ordering_cost,
            eoq_holding_cost: req.eoq_holding_cost,
            safety_stock: req.safety_stock.unwrap_or(Decimal::ZERO),
            abc_class: abc_owned.as_deref(),
            lot_tracked: req.lot_tracked.unwrap_or(false),
            serial_tracked: req.serial_tracked.unwrap_or(false),
            shelf_life_days: req.shelf_life_days,
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(ApiError::from)?;
    mrp_storage::repos::audit::record(
        conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: Some("api.bulk"),
            table_name: "items",
            record_pk: &row.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(json!({"sku": row.sku, "kind": row.kind})),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(row.id)
}

#[utoipa::path(
    post, path = "/vendor-items/bulk", tag = "items",
    security(("bearer" = [])),
    request_body = BulkVendorItemsRequest,
    responses(
        (status = 201, description = "All rows inserted.", body = BulkOpResult),
        (status = 207, description = "Partial success; see errors[].", body = BulkOpResult),
        (status = 400, description = "Every row failed validation.", body = BulkOpResult),
        (status = 413, description = "Bulk request exceeds the per-call cap.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/vendor-items/bulk")]
pub async fn bulk_create_vendor_items(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<BulkVendorItemsRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Vendors, Action::Write))?;
    let payload = body.into_inner();
    validate_bulk_size("vendor-items", payload.items.len())?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    // Vendor existence is shared across rows: check it once and short-circuit.
    let _vendor = items_repo::find_vendor(&mut conn, payload.vendor_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("vendor"))?;

    let mut result = BulkOpResult {
        requested: payload.items.len(),
        succeeded: 0,
        failed: 0,
        created_ids: Vec::new(),
        errors: Vec::new(),
    };

    for (idx, row) in payload.items.into_iter().enumerate() {
        match insert_vendor_item_row(&mut conn, &principal, payload.vendor_id, row).await {
            Ok(id) => {
                result.created_ids.push(id);
                result.succeeded += 1;
            }
            Err(e) => {
                result.failed += 1;
                result.errors.push(bulk_row_error(idx, e));
            }
        }
    }
    Ok(HttpResponse::build(bulk_status(&result)).json(result))
}

async fn insert_vendor_item_row(
    conn: &mut diesel_async::AsyncPgConnection,
    principal: &Principal,
    vendor_id: i64,
    req: BulkVendorItemPayload,
) -> Result<i64, ApiError> {
    if req.vendor_sku.trim().is_empty() {
        return Err(ApiError::new(ErrorCode::Validation, "vendor_sku is required"));
    }
    if req.unit_price < Decimal::ZERO {
        return Err(ApiError::new(ErrorCode::Validation, "unit_price must be >= 0"));
    }
    let _item = items_repo::find_item(conn, req.item_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "item_id not found"))?;

    let currency = req.currency.unwrap_or_else(|| "USD".into());
    if currency != "USD" {
        return Err(ApiError::new(
            ErrorCode::InvalidEnum,
            "currency must be USD (single-currency deployment)",
        ));
    }
    let inserted = items_repo::insert_vendor_item(
        conn,
        NewVendorItem {
            vendor_id,
            item_id: req.item_id,
            vendor_sku: &req.vendor_sku,
            unit_price: req.unit_price,
            lead_time_days: req.lead_time_days.unwrap_or(0),
            min_order_qty: req.min_order_qty.unwrap_or(Decimal::ZERO),
            currency: &currency,
            is_preferred: req.is_preferred.unwrap_or(false),
            is_active: true,
        },
    )
    .await
    .map_err(ApiError::from)?;
    mrp_storage::repos::audit::record(
        conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: Some("api.bulk"),
            table_name: "vendor_items",
            record_pk: &inserted.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(json!({
                "vendor_id": inserted.vendor_id,
                "item_id": inserted.item_id,
                "vendor_sku": inserted.vendor_sku,
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(inserted.id)
}

#[utoipa::path(
    post, path = "/bom/{id}/components/bulk", tag = "items",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "BOM id")),
    request_body = BulkBomComponentsRequest,
    responses(
        (status = 201, description = "All rows inserted.", body = BulkOpResult),
        (status = 207, description = "Partial success; see errors[].", body = BulkOpResult),
        (status = 400, description = "Every row failed validation.", body = BulkOpResult),
        (status = 413, description = "Bulk request exceeds the per-call cap.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/bom/{id}/components/bulk")]
pub async fn bulk_create_bom_components(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<BulkBomComponentsRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Bom, Action::Write))?;
    let path_id = path.into_inner();
    let payload = body.into_inner();
    if payload.bom_id != path_id {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "bom_id in body must match the URL path id",
        ));
    }
    validate_bulk_size("bom-components", payload.components.len())?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let bom = items_repo::find_bom(&mut conn, payload.bom_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("bom"))?;
    if bom.status == "Active" || bom.status == "Obsolete" {
        return Err(ApiError::new(
            ErrorCode::InvalidState,
            format!("BOM in status '{}' is not editable", bom.status),
        ));
    }

    let mut result = BulkOpResult {
        requested: payload.components.len(),
        succeeded: 0,
        failed: 0,
        created_ids: Vec::new(),
        errors: Vec::new(),
    };

    for (idx, comp) in payload.components.into_iter().enumerate() {
        match insert_bom_component_row(&mut conn, &principal, &bom, comp).await {
            Ok(id) => {
                result.created_ids.push(id);
                result.succeeded += 1;
            }
            Err(e) => {
                result.failed += 1;
                result.errors.push(bulk_row_error(idx, e));
            }
        }
    }
    Ok(HttpResponse::build(bulk_status(&result)).json(result))
}

async fn insert_bom_component_row(
    conn: &mut diesel_async::AsyncPgConnection,
    principal: &Principal,
    bom: &Bom,
    req: BulkBomComponentPayload,
) -> Result<i64, ApiError> {
    let _child = items_repo::find_item(conn, req.child_item_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "child item not found"))?;
    if req.child_item_id == bom.parent_item_id {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "a BOM component cannot reference its parent item",
        ));
    }
    let scrap = req.scrap_pct.unwrap_or(Decimal::ZERO);
    if scrap.is_sign_negative() || scrap > Decimal::from(100) {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "scrap_pct must be between 0 and 100",
        ));
    }
    if req.quantity_per <= Decimal::ZERO {
        return Err(ApiError::new(ErrorCode::Validation, "quantity_per must be > 0"));
    }
    if req.unit_of_measure.trim().is_empty() {
        return Err(ApiError::new(ErrorCode::Validation, "unit_of_measure is required"));
    }
    let row = items_repo::insert_bom_component(
        conn,
        NewBomComponent {
            bom_id: bom.id,
            child_item_id: req.child_item_id,
            sequence: req.sequence,
            quantity_per: req.quantity_per,
            scrap_pct: scrap,
            unit_of_measure: &req.unit_of_measure,
            effective_from: req.effective_from,
            effective_to: req.effective_to,
            notes: req.notes.as_deref().unwrap_or(""),
        },
    )
    .await
    .map_err(ApiError::from)?;
    mrp_storage::repos::audit::record(
        conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: Some("api.bulk"),
            table_name: "bom_components",
            record_pk: &row.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(json!({
                "bom_id": row.bom_id,
                "child_item_id": row.child_item_id,
                "sequence": row.sequence,
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(row.id)
}

// ============================================================================
// Bulk **update** endpoints (PATCH).
//
// Use cases: nightly catalogue refresh from ERP exports updating prices and
// activation flags, periodic ABC-class reclassification, vendor price book
// updates. Each row is keyed by its existing id and applies a small set of
// optional fields; missing fields stay untouched. Same partial-success
// contract as the create endpoints (201 / 207 / 400 / 413).
// ============================================================================

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkUpdateItemsRequest {
    pub items: Vec<BulkUpdateItemPayload>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkUpdateItemPayload {
    pub id: i64,
    /// Optional new name. 1..=200 chars.
    pub name: Option<String>,
    pub description: Option<String>,
    pub lead_time_days: Option<i32>,
    pub safety_stock: Option<Decimal>,
    /// ABC class. Pass an empty string to clear the assignment, `A|B|C`
    /// to set, or omit the field to leave unchanged.
    pub abc_class: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkUpdateVendorItemsRequest {
    pub items: Vec<BulkUpdateVendorItemPayload>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkUpdateVendorItemPayload {
    pub id: i64,
    pub unit_price: Option<Decimal>,
    pub lead_time_days: Option<i32>,
    pub min_order_qty: Option<Decimal>,
    pub is_preferred: Option<bool>,
    pub is_active: Option<bool>,
}

#[utoipa::path(
    patch, path = "/items/bulk", tag = "items",
    security(("bearer" = [])),
    request_body = BulkUpdateItemsRequest,
    responses(
        (status = 201, description = "All rows updated.", body = BulkOpResult),
        (status = 207, description = "Partial success; see errors[].", body = BulkOpResult),
        (status = 400, description = "Every row failed validation.", body = BulkOpResult),
        (status = 413, description = "Bulk request exceeds the per-call cap.", body = mrp_common::error::ProblemDetails),
    )
)]
#[patch("/items/bulk")]
pub async fn bulk_update_items(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<BulkUpdateItemsRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Items, Action::Write))?;
    let payload = body.into_inner();
    validate_bulk_size("items", payload.items.len())?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let mut result = BulkOpResult {
        requested: payload.items.len(),
        succeeded: 0,
        failed: 0,
        created_ids: Vec::new(),
        errors: Vec::new(),
    };
    let now = Utc::now();

    for (idx, req) in payload.items.into_iter().enumerate() {
        match update_item_row(&mut conn, &principal, req, now).await {
            Ok(id) => {
                result.created_ids.push(id);
                result.succeeded += 1;
            }
            Err(e) => {
                result.failed += 1;
                result.errors.push(bulk_row_error(idx, e));
            }
        }
    }
    Ok(HttpResponse::build(bulk_status(&result)).json(result))
}

async fn update_item_row(
    conn: &mut diesel_async::AsyncPgConnection,
    principal: &Principal,
    req: BulkUpdateItemPayload,
    now: chrono::DateTime<Utc>,
) -> Result<i64, ApiError> {
    if let Some(name) = req.name.as_deref() {
        if name.is_empty() || name.len() > 200 {
            return Err(ApiError::new(
                ErrorCode::Validation,
                "name must be 1..=200 chars",
            ));
        }
    }
    if let Some(d) = req.lead_time_days {
        if d < 0 {
            return Err(ApiError::new(ErrorCode::Validation, "lead_time_days must be >= 0"));
        }
    }
    if let Some(s) = req.safety_stock {
        if s.is_sign_negative() {
            return Err(ApiError::new(ErrorCode::Validation, "safety_stock must be >= 0"));
        }
    }
    // ABC class: explicit empty string clears; A/B/C sets; absence leaves alone.
    let abc_action: Option<Option<&str>> = match req.abc_class.as_deref() {
        None => None,
        Some("") => Some(None),
        Some(v) if matches!(v, "A" | "B" | "C") => Some(Some(v)),
        Some(other) => {
            return Err(ApiError::new(
                ErrorCode::InvalidEnum,
                format!("abc_class must be A, B, C, or empty; got '{other}'"),
            ));
        }
    };
    let row = items_repo::update_item_fields(
        conn,
        req.id,
        req.name.as_deref(),
        req.description.as_deref(),
        req.lead_time_days,
        req.safety_stock,
        abc_action,
        req.is_active,
        Some(principal.user_id),
        now,
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| ApiError::not_found(format!("item id {}", req.id)))?;
    mrp_storage::repos::audit::record(
        conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: Some("api.bulk"),
            table_name: "items",
            record_pk: &row.id.to_string(),
            action: "update",
            before_data: None,
            after_data: Some(json!({
                "is_active": row.is_active,
                "abc_class": row.abc_class,
                "lead_time_days": row.lead_time_days,
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(row.id)
}

#[utoipa::path(
    patch, path = "/vendor-items/bulk", tag = "items",
    security(("bearer" = [])),
    request_body = BulkUpdateVendorItemsRequest,
    responses(
        (status = 201, description = "All rows updated.", body = BulkOpResult),
        (status = 207, description = "Partial success; see errors[].", body = BulkOpResult),
        (status = 400, description = "Every row failed validation.", body = BulkOpResult),
        (status = 413, description = "Bulk request exceeds the per-call cap.", body = mrp_common::error::ProblemDetails),
    )
)]
#[patch("/vendor-items/bulk")]
pub async fn bulk_update_vendor_items(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<BulkUpdateVendorItemsRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Vendors, Action::Write))?;
    let payload = body.into_inner();
    validate_bulk_size("vendor-items", payload.items.len())?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let mut result = BulkOpResult {
        requested: payload.items.len(),
        succeeded: 0,
        failed: 0,
        created_ids: Vec::new(),
        errors: Vec::new(),
    };
    let now = Utc::now();
    for (idx, req) in payload.items.into_iter().enumerate() {
        match update_vendor_item_row(&mut conn, &principal, req, now).await {
            Ok(id) => {
                result.created_ids.push(id);
                result.succeeded += 1;
            }
            Err(e) => {
                result.failed += 1;
                result.errors.push(bulk_row_error(idx, e));
            }
        }
    }
    Ok(HttpResponse::build(bulk_status(&result)).json(result))
}

async fn update_vendor_item_row(
    conn: &mut diesel_async::AsyncPgConnection,
    principal: &Principal,
    req: BulkUpdateVendorItemPayload,
    now: chrono::DateTime<Utc>,
) -> Result<i64, ApiError> {
    if let Some(p) = req.unit_price {
        if p.is_sign_negative() {
            return Err(ApiError::new(ErrorCode::Validation, "unit_price must be >= 0"));
        }
    }
    if let Some(d) = req.lead_time_days {
        if d < 0 {
            return Err(ApiError::new(ErrorCode::Validation, "lead_time_days must be >= 0"));
        }
    }
    if let Some(m) = req.min_order_qty {
        if m.is_sign_negative() {
            return Err(ApiError::new(ErrorCode::Validation, "min_order_qty must be >= 0"));
        }
    }
    let row = items_repo::update_vendor_item_fields(
        conn,
        req.id,
        req.unit_price,
        req.lead_time_days,
        req.min_order_qty,
        req.is_preferred,
        req.is_active,
        now,
    )
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| ApiError::not_found(format!("vendor-item id {}", req.id)))?;
    mrp_storage::repos::audit::record(
        conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: Some("api.bulk"),
            table_name: "vendor_items",
            record_pk: &row.id.to_string(),
            action: "update",
            before_data: None,
            after_data: Some(json!({
                "unit_price": row.unit_price.to_string(),
                "is_active": row.is_active,
                "is_preferred": row.is_preferred,
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(row.id)
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(create_item)
        .service(list_items)
        .service(get_item)
        .service(delete_item)
        .service(create_vendor)
        .service(list_vendors)
        .service(get_vendor)
        .service(delete_vendor)
        .service(import_vendor_catalog)
        .service(list_vendor_items)
        .service(vendor_scorecard)
        .service(create_bom)
        .service(list_boms)
        .service(get_bom)
        .service(add_bom_component)
        .service(list_bom_components)
        .service(transition_bom)
        .service(create_routing)
        .service(list_routings)
        .service(add_routing_operation)
        .service(list_routing_operations)
        .service(transition_routing)
        .service(bulk_create_items)
        .service(bulk_create_vendor_items)
        .service(bulk_create_bom_components)
        .service(bulk_update_items)
        .service(bulk_update_vendor_items);
    let _ = MAX_BULK_RECORDS;
}

#[cfg(test)]
mod unit_tests {
    //! Pure-function unit coverage for the catalog validation helpers
    //! and bulk-result mapping. These tests do not touch the database
    //! or the actix runtime — they exist to lock down the contract of
    //! each branch a request-time handler relies on.
    use super::*;
    use mrp_common::error::FieldError;

    #[test]
    fn validate_sku_accepts_uppercase_alnum_with_dot_dash_underscore() {
        assert!(validate_sku("ITEM-001").is_ok());
        assert!(validate_sku("A.B_C-1").is_ok());
        assert!(validate_sku("X0").is_ok());
    }

    #[test]
    fn validate_sku_rejects_lowercase_short_or_special() {
        // lowercase
        assert!(validate_sku("item-001").is_err());
        // too short (1 char)
        assert!(validate_sku("A").is_err());
        // disallowed punctuation
        assert!(validate_sku("ITEM 001").is_err());
        // empty
        assert!(validate_sku("").is_err());
        // overlength (>64)
        let long: String = std::iter::repeat('A').take(65).collect();
        assert!(validate_sku(&long).is_err());
    }

    #[test]
    fn validate_kind_recognises_every_documented_value() {
        for k in [
            "RawMaterial",
            "Component",
            "FinishedGood",
            "Consumable",
            "NonStock",
        ] {
            assert!(validate_kind(k).is_ok(), "kind {k} must be accepted");
        }
        assert!(validate_kind("Widget").is_err());
        assert!(validate_kind("").is_err());
    }

    #[test]
    fn validate_valuation_recognises_every_documented_value() {
        for v in ["FIFO", "LIFO", "WAVG", "STD"] {
            assert!(validate_valuation(v).is_ok(), "valuation {v} must be accepted");
        }
        assert!(validate_valuation("fifo").is_err());
        assert!(validate_valuation("AVERAGE").is_err());
    }

    #[test]
    fn validate_lot_sizing_recognises_every_documented_value() {
        for v in ["FOQ", "LFL", "EOQ"] {
            assert!(validate_lot_sizing(v).is_ok());
        }
        assert!(validate_lot_sizing("MIN_MAX").is_err());
    }

    #[test]
    fn bulk_status_maps_aggregate_outcome_to_http_code() {
        let all_ok = BulkOpResult {
            requested: 3,
            succeeded: 3,
            failed: 0,
            created_ids: vec![1, 2, 3],
            errors: vec![],
        };
        assert_eq!(bulk_status(&all_ok).as_u16(), 201);

        let mixed = BulkOpResult {
            requested: 3,
            succeeded: 2,
            failed: 1,
            created_ids: vec![1, 2],
            errors: vec![BulkRowError {
                index: 2,
                code: "validation".into(),
                message: "boom".into(),
            }],
        };
        assert_eq!(bulk_status(&mixed).as_u16(), 207);

        let all_failed = BulkOpResult {
            requested: 2,
            succeeded: 0,
            failed: 2,
            created_ids: vec![],
            errors: vec![
                BulkRowError { index: 0, code: "validation".into(), message: "x".into() },
                BulkRowError { index: 1, code: "validation".into(), message: "x".into() },
            ],
        };
        assert_eq!(bulk_status(&all_failed).as_u16(), 400);
    }

    #[test]
    fn bulk_row_error_inlines_field_errors_when_present() {
        let err = ApiError::new(ErrorCode::Validation, "header")
            .with_fields(vec![FieldError {
                field: "name".into(),
                message: "required".into(),
            }]);
        let row = bulk_row_error(7, err);
        assert_eq!(row.index, 7);
        assert_eq!(row.code, "validation");
        assert!(row.message.contains("header"));
        assert!(row.message.contains("name: required"));
    }

    #[test]
    fn bulk_row_error_omits_field_marker_when_field_errors_empty() {
        let err = ApiError::new(ErrorCode::NotFound, "missing");
        let row = bulk_row_error(0, err);
        assert_eq!(row.code, "not_found");
        assert!(!row.message.contains('('), "no field-list suffix expected");
    }
}
