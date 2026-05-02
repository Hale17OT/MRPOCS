//! OpenAPI document assembly and Swagger UI mount.
//!
//! Access to `/openapi.json` and `/swagger-ui/*` honours
//! [`AppConfig::public_openapi`](mrp_common::config::AppConfig):
//!
//! * `public_openapi = true`  — anonymous access (development default).
//! * `public_openapi = false` — authenticated callers holding the
//!   `system:read` permission only.
//!
//! Callers without the right token receive `401 unauthorized` (missing /
//! invalid bearer token) or `403 forbidden` (token lacks `system:read`)
//! via the canonical `ApiError` problem+json envelope.

use actix_web::dev::Payload;
use actix_web::{get, web, FromRequest, HttpRequest, HttpResponse};
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::middleware::Principal;
use crate::{
    audit, auth, catalog, finance, health, inventory, metrics, mrp, notifications, org,
    procurement, production, quality, reporting, sales, system_params, users, AppState,
};
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode, FieldError, ProblemDetails};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Manufacturing Resource Planning & Operations Control System",
        version = "0.1.0",
        description = "Multi-plant production planning, BOM, MRP, procurement, inventory, quality, finance, and reporting backend. All times are 12-hour with timezone offset, all dates are MM/DD/YYYY. All amounts are USD.\n\n\
            ## Conventions\n\
            * **Auth**: every endpoint except `/healthz`, `/readyz`, `/metrics`, and (in public mode) `/openapi.json` requires a bearer token from `POST /auth/login`.\n\
            * **Errors**: every error response is `application/problem+json` shaped as `ProblemDetails` with a stable `code`. The most common codes are documented per-endpoint; the universal set (`unauthorized`, `forbidden`, `validation`, `not_found`, `conflict`, `unprocessable`, `payload_too_large`, `internal`) is injected globally so every operation lists 401/403/500 by default.\n\
            * **Pagination**: list endpoints use the shared `PageParams` query (`page`, `size`, max 500) and respond with a paginated envelope `{ items, page, size, total, total_pages }`.\n\
            * **Bulk writes**: bulk endpoints accept up to 1,000 records per request and return a `BulkOpResult` envelope with per-row `errors[]`. Status codes are 201 (all OK), 207 (mixed), 400 (none OK), 413 (over cap).\n\
            * **Plant scope**: object-level authorisation is enforced for every plant-bound mutation; cross-plant access from a scoped principal yields `403 forbidden`."
    ),
    servers(
        (url = "/", description = "Local container")
    ),
    paths(
        health::healthz,
        health::readyz,
        metrics::metrics_endpoint,
        auth::login,
        auth::refresh,
        auth::logout,
        users::me,
        users::list_users,
        users::create_user,
        users::get_user,
        users::delete_user,
        users::grant_role,
        org::create_plant,
        org::list_plants,
        org::get_plant,
        org::update_plant,
        org::delete_plant,
        org::create_warehouse,
        org::list_warehouses,
        org::get_warehouse,
        org::delete_warehouse,
        org::create_bin_location,
        org::list_bin_locations,
        org::delete_bin_location,
        org::create_production_line,
        org::list_production_lines,
        org::delete_production_line,
        org::create_work_center,
        org::list_work_centers,
        org::delete_work_center,
        org::create_shift,
        org::list_shifts,
        org::delete_shift,
        org::assign_shift,
        org::work_center_capacity,
        catalog::create_item,
        catalog::list_items,
        catalog::get_item,
        catalog::delete_item,
        catalog::create_vendor,
        catalog::list_vendors,
        catalog::get_vendor,
        catalog::delete_vendor,
        catalog::import_vendor_catalog,
        catalog::list_vendor_items,
        catalog::create_bom,
        catalog::list_boms,
        catalog::get_bom,
        catalog::add_bom_component,
        catalog::list_bom_components,
        catalog::transition_bom,
        catalog::create_routing,
        catalog::list_routings,
        catalog::add_routing_operation,
        catalog::list_routing_operations,
        catalog::transition_routing,
        catalog::vendor_scorecard,
        inventory::list_balances,
        inventory::list_lots,
        inventory::post_movement,
        inventory::create_cycle_count_plan,
        inventory::add_cycle_count_line,
        inventory::post_cycle_count_line,
        inventory::close_cycle_count,
        mrp::create_run,
        mrp::get_run,
        mrp::list_exceptions,
        mrp::release_planned_order,
        mrp::release_planned_requisition,
        procurement::create_po,
        procurement::get_po,
        procurement::approve_po,
        procurement::post_receipt,
        procurement::post_invoice,
        procurement::three_way_match,
        production::create_production_order,
        production::get_production_order,
        production::release_order,
        production::issue_materials,
        production::complete_order,
        quality::create_plan,
        quality::upsert_defect_code,
        quality::create_inspection,
        quality::list_ncrs,
        finance::post_rollup,
        finance::post_voucher,
        finance::get_voucher,
        finance::post_variance,
        finance::list_variances,
        finance::list_gl_accounts,
        finance::list_ar_invoices,
        finance::sweep_auto_cancel,
        notifications::list,
        notifications::mark_read,
        reporting::list_reports,
        reporting::run_report,
        sales::create_lead,
        sales::list_leads,
        sales::create_order,
        sales::list_orders,
        sales::create_return,
        sales::list_returns,
        catalog::bulk_create_items,
        catalog::bulk_create_vendor_items,
        catalog::bulk_create_bom_components,
        catalog::bulk_update_items,
        catalog::bulk_update_vendor_items,
        org::bulk_create_warehouses,
        org::bulk_create_production_lines,
        system_params::list_params,
        system_params::get_param,
        system_params::update_param,
        audit::list_events,
    ),
    components(
        schemas(
            health::LivenessResponse,
            health::ReadinessResponse,
            ProblemDetails,
            FieldError,
            mrp_common::error::ErrorCode,
            auth::LoginRequest,
            auth::RefreshRequest,
            auth::LogoutRequest,
            auth::TokenPair,
            users::UserView,
            users::CreateUserRequest,
            users::GrantRoleRequest,
            org::CreatePlantRequest,
            org::UpdatePlantRequest,
            org::CreateWarehouseRequest,
            org::CreateBinLocationRequest,
            org::CreateProductionLineRequest,
            org::CreateWorkCenterRequest,
            org::CreateShiftRequest,
            org::AssignShiftRequest,
            org::PlantView,
            org::WarehouseView,
            org::BinLocationView,
            org::ProductionLineView,
            org::WorkCenterView,
            org::ShiftView,
            org::CapacityDay,
            org::CapacityReport,
            catalog::CreateItemRequest,
            catalog::ItemView,
            catalog::CreateVendorRequest,
            catalog::VendorView,
            catalog::CreateBomRequest,
            catalog::CreateBomComponentRequest,
            catalog::BomView,
            catalog::CreateRoutingRequest,
            catalog::CreateRoutingOperationRequest,
            catalog::TransitionRequest,
            catalog::VendorImportReport,
            catalog::VendorImportError,
            inventory::MovementRequest,
            inventory::MovementResult,
            inventory::CreateCycleCountPlanRequest,
            inventory::AddCountLineRequest,
            inventory::PostCountLineRequest,
            mrp::MrpRunRequest,
            mrp::MrpDemandRequest,
            mrp::MrpRunResponse,
            procurement::CreatePoRequest,
            procurement::CreatePoLineRequest,
            procurement::ReceiptRequest,
            procurement::ReceiptLineRequest,
            procurement::InvoiceRequest,
            procurement::InvoiceLineRequest,
            procurement::MatchRequest,
            procurement::MatchView,
            procurement::MatchLineDetail,
            procurement::PoView,
            catalog::VendorScorecard,
            production::CreateProductionOrderRequest,
            production::MaterialIssueRequest,
            production::CompletionRequest,
            production::CompletionResult,
            quality::CreateInspectionPlanRequest,
            quality::CreateInspectionRequest,
            quality::InspectionDefectRequest,
            quality::InspectionResult,
            quality::UpsertDefectCodeRequest,
            finance::RollupRequest,
            finance::RollupView,
            finance::PostVoucherRequest,
            finance::VoucherLineRequest,
            finance::VoucherView,
            finance::PostVarianceRequest,
            finance::SweepAutoCancelRequest,
            finance::SweepAutoCancelResult,
            reporting::ReportInfo,
            reporting::RunReportRequest,
            mrp_storage::models::sales::CreateSalesLeadRequest,
            mrp_storage::models::sales::CreateSalesOrderRequest,
            mrp_storage::models::sales::CreateSalesOrderLineRequest,
            mrp_storage::models::sales::CreateSalesReturnRequest,
            mrp_storage::models::sales::SalesLead,
            mrp_storage::models::sales::SalesOrder,
            mrp_storage::models::sales::SalesOrderLine,
            mrp_storage::models::sales::SalesReturn,
            catalog::BulkItemsRequest,
            catalog::BulkVendorItemsRequest,
            catalog::BulkBomComponentsRequest,
            catalog::BulkVendorItemPayload,
            catalog::BulkBomComponentPayload,
            catalog::BulkUpdateItemsRequest,
            catalog::BulkUpdateItemPayload,
            catalog::BulkUpdateVendorItemsRequest,
            catalog::BulkUpdateVendorItemPayload,
            org::BulkWarehousesRequest,
            org::BulkProductionLinesRequest,
            mrp_common::pagination::BulkOpResult,
            mrp_common::pagination::BulkRowError,
            system_params::UpdateParamRequest,
        )
    ),
    modifiers(&SecurityAddon, &ResponseEnrichmentAddon),
    tags(
        (name = "system", description = "Liveness, readiness, and observability endpoints."),
        (name = "auth", description = "Authentication and token lifecycle."),
        (name = "users", description = "User and RBAC management."),
        (name = "org", description = "Plants, warehouses, work centers (Phase 3)."),
        (name = "items", description = "Item master, vendors, BOM, routing (Phase 4)."),
        (name = "inventory", description = "Lots, serials, balances, costing (Phase 5)."),
        (name = "mrp", description = "MRP run and planned-order release (Phase 6)."),
        (name = "procurement", description = "Purchase orders, receipts, three-way match (Phase 7)."),
        (name = "production", description = "Production orders and completions (Phase 8)."),
        (name = "quality", description = "Inspections and non-conformance reports (Phase 8)."),
        (name = "finance", description = "Cost rollup, variances, AR/AP, GL vouchers (Phase 9)."),
        (name = "reporting", description = "Configurable reports and CSV export (Phase 10)."),
        (name = "notifications", description = "In-app alerts (Phase 10)."),
        (name = "sales", description = "Sales leads, orders, and returns backing commerce reports (Phase 13)."),
        (name = "system-params", description = "Configuration parameters and audit (Phase 11).")
    )
)]
pub struct ApiDoc;

impl ApiDoc {
    pub fn document() -> utoipa::openapi::OpenApi {
        Self::openapi()
    }
}

struct SecurityAddon;

impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .bearer_format("JWT")
                        .description(Some("Access token issued by POST /auth/login"))
                        .build(),
                ),
            );
        }
    }
}

/// Adds the canonical `401`, `403`, and `500` problem+json responses to
/// every operation that carries a `bearer` security requirement. Lets
/// the per-handler annotations focus on the success and per-endpoint
/// failure cases (validation errors, 404s, business conflicts) without
/// repeating the universal contract on every line.
struct ResponseEnrichmentAddon;

impl utoipa::Modify for ResponseEnrichmentAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::path::Operation;
        use utoipa::openapi::{ContentBuilder, RefOr, ResponseBuilder};

        let problem_ref =
            utoipa::openapi::schema::Ref::from_schema_name("ProblemDetails");
        let problem_content = ContentBuilder::new().schema(Some(problem_ref)).build();

        let mk = |description: &str| -> RefOr<utoipa::openapi::Response> {
            RefOr::T(
                ResponseBuilder::new()
                    .description(description)
                    .content("application/problem+json", problem_content.clone())
                    .build(),
            )
        };

        let inject = |op: &mut Operation| {
            let is_secured = op
                .security
                .as_ref()
                .map(|s| !s.is_empty())
                .unwrap_or(false);
            if !is_secured {
                return;
            }
            let responses = &mut op.responses.responses;
            responses
                .entry("401".into())
                .or_insert_with(|| mk("Missing or invalid bearer token."));
            responses
                .entry("403".into())
                .or_insert_with(|| {
                    mk("Authenticated principal lacks the required permission or plant scope.")
                });
            responses
                .entry("500".into())
                .or_insert_with(|| mk("Internal server error."));
        };

        for path_item in openapi.paths.paths.values_mut() {
            if let Some(op) = path_item.get.as_mut()     { inject(op); }
            if let Some(op) = path_item.post.as_mut()    { inject(op); }
            if let Some(op) = path_item.put.as_mut()     { inject(op); }
            if let Some(op) = path_item.patch.as_mut()   { inject(op); }
            if let Some(op) = path_item.delete.as_mut()  { inject(op); }
            if let Some(op) = path_item.head.as_mut()    { inject(op); }
            if let Some(op) = path_item.options.as_mut() { inject(op); }
            if let Some(op) = path_item.trace.as_mut()   { inject(op); }
        }
    }
}

pub fn registered_paths() -> Vec<String> {
    let doc = ApiDoc::document();
    doc.paths.paths.keys().cloned().collect()
}

/// Centralised access guard for OpenAPI surface endpoints.
///
/// * When `public_openapi` is true the function is a no-op.
/// * Otherwise the request must carry a valid bearer token whose principal
///   holds the `system:read` permission. Missing tokens are rejected as
///   `401 unauthorized`; valid tokens lacking the permission as
///   `403 forbidden`.
async fn require_openapi_access(state: &AppState, req: &HttpRequest) -> Result<(), ApiError> {
    if state.config.public_openapi {
        return Ok(());
    }
    let mut empty = Payload::None;
    let principal = Principal::from_request(req, &mut empty).await?;
    principal.require(Permission::new(Domain::System, Action::Read))
}

#[get("/openapi.json")]
pub async fn openapi_json_handler(
    state: web::Data<AppState>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    require_openapi_access(&state, &req).await?;
    let doc = ApiDoc::document();
    // utoipa::openapi::OpenApi serializes as JSON.
    let json = serde_json::to_value(&doc)
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("openapi serialize: {e}")))?;
    Ok(HttpResponse::Ok().json(json))
}

#[get("/swagger-ui")]
pub async fn swagger_ui_redirect(
    state: web::Data<AppState>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    require_openapi_access(&state, &req).await?;
    Ok(HttpResponse::TemporaryRedirect()
        .insert_header(("Location", "/swagger-ui/index.html"))
        .finish())
}

/// Wildcard handler used **only in private OpenAPI mode**. Any
/// `/swagger-ui/...` URL is gated behind the same auth as
/// `/openapi.json`; on success we delegate to the bundled SwaggerUi assets
/// by redirecting to the spec rather than serving the bundled HTML
/// directly (which has no facility for receiving a token).
#[get("/swagger-ui/{tail:.*}")]
pub async fn swagger_ui_private(
    state: web::Data<AppState>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    require_openapi_access(&state, &req).await?;
    // Render a minimal Swagger UI shell loaded from CDN so the browser
    // can append its bearer token via the "Authorize" button. In private
    // mode the bundled static assets are intentionally not served — the
    // shell is enough for interactive use by authorised callers.
    let html = include_str!("private_swagger_ui.html");
    Ok(HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(html))
}

/// Configure OpenAPI routes.
///
/// In **public** mode the full Swagger UI (with bundled assets) is mounted
/// alongside the JSON endpoint, both anonymous. In **private** mode the
/// JSON endpoint and a minimal Swagger UI shell are mounted under a
/// permission gate.
pub fn configure_with_visibility(cfg: &mut web::ServiceConfig, public_openapi: bool) {
    cfg.service(openapi_json_handler);
    cfg.service(swagger_ui_redirect);
    if public_openapi {
        cfg.service(
            SwaggerUi::new("/swagger-ui/{_:.*}").url("/openapi.json", ApiDoc::document()),
        );
    } else {
        // The same path pattern but gated through our handler. Keeps the
        // attack surface clean: there is no anonymous static file route.
        cfg.service(swagger_ui_private);
    }
}

/// Backwards-compatible entrypoint defaulting to **public** OpenAPI mode.
///
/// Callers that need to honour [`AppConfig::public_openapi`] should call
/// [`configure_with_visibility`] directly.
pub fn configure(cfg: &mut web::ServiceConfig) {
    configure_with_visibility(cfg, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_document_has_phase1_paths() {
        let doc = ApiDoc::document();
        let paths: Vec<&str> = doc.paths.paths.keys().map(|s| s.as_str()).collect();
        assert!(paths.contains(&"/healthz"));
        assert!(paths.contains(&"/readyz"));
        assert!(paths.contains(&"/metrics"));
    }

    #[test]
    fn openapi_document_has_phase2_paths() {
        let doc = ApiDoc::document();
        let paths: Vec<&str> = doc.paths.paths.keys().map(|s| s.as_str()).collect();
        for expected in [
            "/auth/login",
            "/auth/refresh",
            "/auth/logout",
            "/users/me",
            "/users",
            "/users/{id}",
            "/users/{id}/roles",
        ] {
            assert!(paths.contains(&expected), "missing path {expected}");
        }
    }

    #[test]
    fn openapi_document_advertises_us_date_format() {
        let doc = ApiDoc::document();
        let desc = doc.info.description.unwrap_or_default();
        assert!(desc.contains("MM/DD/YYYY"));
        assert!(desc.contains("12-hour"));
    }

    #[test]
    fn openapi_document_has_bearer_security_scheme() {
        let doc = ApiDoc::document();
        let comps = doc.components.expect("components present");
        assert!(comps.security_schemes.contains_key("bearer"));
    }

    #[test]
    fn openapi_document_includes_ar_and_sweep_endpoints() {
        let doc = ApiDoc::document();
        let paths: Vec<&str> = doc.paths.paths.keys().map(|s| s.as_str()).collect();
        assert!(paths.contains(&"/finance/ar-invoices"));
        assert!(paths.contains(&"/system/orders/auto-cancel"));
    }
}
