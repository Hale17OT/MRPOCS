//! Phase 13 sales / returns endpoints.
//!
//! These endpoints persist the source data that backs the commerce-style
//! reports (`sales_conversion`, `return_rate`, `gmv`). They follow the same
//! conventions as the rest of the API surface:
//!
//! * JWT bearer authentication with `(domain, action)` permission checks.
//! * Plant-scoped principals may only write rows whose `plant_id` is in
//!   scope; cross-plant writes are rejected with `403 forbidden`.
//! * Every mutating handler records an `audit_log` row through the
//!   application-layer audit repository.
//! * Validation errors return `400` with structured `FieldError` entries;
//!   bulk-size overruns return `413 payload_too_large`.
//!
//! The catalogue uses the `Procurement` / `Reporting` permission domains
//! because the existing permission grid does not carve out a dedicated
//! "sales" domain — adding one would expand the public RBAC surface beyond
//! what this change requires. Read access is gated by `reporting:read`
//! (same as the downstream reports); write access by
//! `procurement:write` (already held by the Procurement Officer and
//! System Administrator roles).

use actix_web::{get, post, web, HttpResponse};
use chrono::Utc;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode, FieldError};
use mrp_common::pagination::{PageParams, PageResponse, PaginationLimits, MAX_BULK_RECORDS};
use mrp_storage::models::sales::*;
use mrp_storage::repos::sales as sales_repo;
use rust_decimal::Decimal;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::middleware::{require_plant_access, Principal};
use crate::AppState;

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

// ===========================================================================
// Leads
// ===========================================================================

#[utoipa::path(
    post, path = "/sales/leads", tag = "sales",
    security(("bearer" = [])),
    request_body = CreateSalesLeadRequest,
    responses(
        (status = 201, description = "Lead recorded."),
        (status = 403, description = "Plant scope violation.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/sales/leads")]
pub async fn create_lead(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateSalesLeadRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Write))?;
    let req = body.into_inner();
    let captured_at = req.captured_at.unwrap_or_else(Utc::now);
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    require_plant_access(&mut conn, &principal, req.plant_id).await?;
    let label = req.customer_label.clone().unwrap_or_default();
    let row = sales_repo::insert_lead(
        &mut conn,
        NewSalesLead {
            plant_id: req.plant_id,
            captured_at,
            source: req.source.trim(),
            customer_label: label.trim(),
            converted_order_id: None,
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
            table_name: "sales_leads",
            record_pk: &row.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(serde_json::json!({
                "source": row.source,
                "plant_id": row.plant_id,
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Created().json(row))
}

#[utoipa::path(
    get, path = "/sales/leads", tag = "sales",
    security(("bearer" = [])),
    params(PageParams),
    responses((status = 200, description = "Paginated leads."))
)]
#[get("/sales/leads")]
pub async fn list_leads(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Reporting, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = sales_repo::list_leads(&mut conn, page.offset(), page.limit())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(rows, &page, total)))
}

// ===========================================================================
// Orders (single + bulk)
// ===========================================================================

#[utoipa::path(
    post, path = "/sales/orders", tag = "sales",
    security(("bearer" = [])),
    request_body = CreateSalesOrderRequest,
    responses(
        (status = 201, description = "Sales order recorded."),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
        (status = 403, description = "Plant scope violation.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/sales/orders")]
pub async fn create_order(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateSalesOrderRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Write))?;
    let req = body.into_inner();
    validate_order_payload(&req)?;

    let ordered_at = req.ordered_at.unwrap_or_else(Utc::now);
    let order_number = req.order_number.trim().to_string();
    let customer = req.customer_label.clone().unwrap_or_default();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    require_plant_access(&mut conn, &principal, req.plant_id).await?;

    let lines: Vec<NewSalesOrderLine> = req
        .lines
        .iter()
        .enumerate()
        .map(|(idx, l)| NewSalesOrderLine {
            sales_order_id: 0, // assigned inside transaction
            line_number: (idx as i32) + 1,
            item_id: l.item_id,
            quantity: l.quantity,
            unit_price: l.unit_price,
            line_total: (l.quantity * l.unit_price).round_dp(4),
        })
        .collect();

    let (order, line_rows) = sales_repo::insert_order_with_lines(
        &mut conn,
        NewSalesOrder {
            order_number: &order_number,
            plant_id: req.plant_id,
            customer_label: customer.trim(),
            ordered_at,
            currency: "USD",
            total_amount: Decimal::ZERO,
            status: "Confirmed",
            lead_id: req.lead_id,
            created_by: Some(principal.user_id),
        },
        lines,
    )
    .await
    .map_err(ApiError::from)?;

    if let Some(lead) = req.lead_id {
        sales_repo::link_lead_to_order(&mut conn, lead, order.id)
            .await
            .map_err(ApiError::from)?;
    }

    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "sales_orders",
            record_pk: &order.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(serde_json::json!({
                "order_number": order.order_number,
                "plant_id": order.plant_id,
                "total_amount": order.total_amount.to_string(),
                "line_count": line_rows.len(),
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Created().json(serde_json::json!({
        "order": order,
        "lines": line_rows,
    })))
}

#[utoipa::path(
    get, path = "/sales/orders", tag = "sales",
    security(("bearer" = [])),
    params(PageParams, ("plant_id" = Option<i64>, Query, description = "Filter by plant.")),
    responses((status = 200, description = "Paginated sales orders."))
)]
#[get("/sales/orders")]
pub async fn list_orders(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
    filter: web::Query<OrderListFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Reporting, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = sales_repo::list_orders(
        &mut conn,
        filter.plant_id,
        page.offset(),
        page.limit(),
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(rows, &page, total)))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct OrderListFilter {
    pub plant_id: Option<i64>,
}

// ===========================================================================
// Returns
// ===========================================================================

#[utoipa::path(
    post, path = "/sales/returns", tag = "sales",
    security(("bearer" = [])),
    request_body = CreateSalesReturnRequest,
    responses(
        (status = 201, description = "Return recorded."),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
        (status = 403, description = "Plant scope violation.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/sales/returns")]
pub async fn create_return(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateSalesReturnRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Procurement, Action::Write))?;
    let req = body.into_inner();
    if req.quantity <= Decimal::ZERO {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "quantity must be > 0",
        ));
    }
    if req.refund_amount < Decimal::ZERO {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "refund_amount must be >= 0",
        ));
    }
    let returned_at = req.returned_at.unwrap_or_else(Utc::now);
    let reason = req.reason_code.unwrap_or_else(|| "unspecified".into());
    let rma_number = req.rma_number.trim().to_string();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    require_plant_access(&mut conn, &principal, req.plant_id).await?;
    let row = sales_repo::insert_return(
        &mut conn,
        NewSalesReturn {
            rma_number: &rma_number,
            sales_order_id: req.sales_order_id,
            plant_id: req.plant_id,
            item_id: req.item_id,
            returned_at,
            quantity: req.quantity,
            refund_amount: req.refund_amount,
            reason_code: reason.trim(),
            status: "Pending",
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
            table_name: "sales_returns",
            record_pk: &row.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(serde_json::json!({
                "rma_number": row.rma_number,
                "sales_order_id": row.sales_order_id,
                "plant_id": row.plant_id,
                "refund_amount": row.refund_amount.to_string(),
            })),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Created().json(row))
}

#[utoipa::path(
    get, path = "/sales/returns", tag = "sales",
    security(("bearer" = [])),
    params(PageParams, ("plant_id" = Option<i64>, Query, description = "Filter by plant.")),
    responses((status = 200, description = "Paginated returns."))
)]
#[get("/sales/returns")]
pub async fn list_returns(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
    filter: web::Query<OrderListFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Reporting, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = sales_repo::list_returns(
        &mut conn,
        filter.plant_id,
        page.offset(),
        page.limit(),
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(rows, &page, total)))
}

// ===========================================================================
// Validation helpers
// ===========================================================================

fn validate_order_payload(req: &CreateSalesOrderRequest) -> Result<(), ApiError> {
    if req.order_number.trim().is_empty() {
        return Err(ApiError::new(ErrorCode::Validation, "order_number required"));
    }
    if req.lines.is_empty() {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "at least one line is required",
        ));
    }
    if req.lines.len() > MAX_BULK_RECORDS {
        return Err(ApiError::new(
            ErrorCode::PayloadTooLarge,
            format!(
                "sales order accepts at most {MAX_BULK_RECORDS} lines, got {}",
                req.lines.len()
            ),
        ));
    }
    let mut field_errs = Vec::new();
    for (idx, line) in req.lines.iter().enumerate() {
        if line.quantity <= Decimal::ZERO {
            field_errs.push(FieldError {
                field: format!("lines[{idx}].quantity"),
                message: "must be > 0".into(),
            });
        }
        if line.unit_price < Decimal::ZERO {
            field_errs.push(FieldError {
                field: format!("lines[{idx}].unit_price"),
                message: "must be >= 0".into(),
            });
        }
    }
    if !field_errs.is_empty() {
        return Err(
            ApiError::new(ErrorCode::Validation, "line validation failed").with_fields(field_errs),
        );
    }
    Ok(())
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(create_lead)
        .service(list_leads)
        .service(create_order)
        .service(list_orders)
        .service(create_return)
        .service(list_returns);
}

#[cfg(test)]
mod unit_tests {
    //! Pure-function coverage for the sales-order body validator. The
    //! handler delegates every per-line validation to this function, so
    //! locking its branches down here ensures malformed payloads can
    //! never reach the database.
    use super::*;
    use mrp_storage::models::sales::{CreateSalesOrderLineRequest, CreateSalesOrderRequest};
    use rust_decimal::Decimal;

    fn one_line(qty: &str, price: &str) -> CreateSalesOrderLineRequest {
        CreateSalesOrderLineRequest {
            item_id: 1,
            quantity: qty.parse::<Decimal>().unwrap(),
            unit_price: price.parse::<Decimal>().unwrap(),
        }
    }

    fn order(order_number: &str, lines: Vec<CreateSalesOrderLineRequest>) -> CreateSalesOrderRequest {
        CreateSalesOrderRequest {
            order_number: order_number.into(),
            plant_id: 1,
            customer_label: None,
            lead_id: None,
            ordered_at: None,
            lines,
        }
    }

    #[test]
    fn accepts_well_formed_order() {
        let r = order("ORD1", vec![one_line("1", "10"), one_line("2", "5")]);
        assert!(validate_order_payload(&r).is_ok());
    }

    #[test]
    fn rejects_blank_order_number() {
        let r = order("   ", vec![one_line("1", "1")]);
        let err = validate_order_payload(&r).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
        assert!(err.detail.contains("order_number"));
    }

    #[test]
    fn rejects_empty_lines_array() {
        let r = order("ORD1", vec![]);
        let err = validate_order_payload(&r).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
        assert!(err.detail.contains("line"));
    }

    #[test]
    fn rejects_lines_above_cap() {
        let too_many: Vec<_> = (0..MAX_BULK_RECORDS + 1).map(|_| one_line("1", "1")).collect();
        let r = order("ORD1", too_many);
        let err = validate_order_payload(&r).unwrap_err();
        assert_eq!(err.code, ErrorCode::PayloadTooLarge);
    }

    #[test]
    fn rejects_zero_or_negative_quantity_per_line() {
        let r = order("ORD1", vec![one_line("0", "10")]);
        let err = validate_order_payload(&r).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
        assert!(err.field_errors.iter().any(|f| f.field.contains("quantity")));

        let r = order("ORD1", vec![one_line("-1", "10")]);
        let err = validate_order_payload(&r).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
    }

    #[test]
    fn rejects_negative_unit_price_per_line() {
        let r = order("ORD1", vec![one_line("1", "-1")]);
        let err = validate_order_payload(&r).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
        assert!(err
            .field_errors
            .iter()
            .any(|f| f.field.contains("unit_price")));
    }

    #[test]
    fn reports_every_failing_line_index() {
        let r = order(
            "ORD1",
            vec![
                one_line("0", "1"),  // bad quantity at index 0
                one_line("1", "1"),  // ok
                one_line("1", "-1"), // bad price at index 2
            ],
        );
        let err = validate_order_payload(&r).unwrap_err();
        let fields: Vec<String> = err.field_errors.iter().map(|f| f.field.clone()).collect();
        assert!(fields.iter().any(|f| f == "lines[0].quantity"));
        assert!(fields.iter().any(|f| f == "lines[2].unit_price"));
    }
}
