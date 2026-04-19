//! Organisational master-data endpoints: plants, warehouses, bin locations,
//! production lines, work centers, shifts, work-center shift assignments,
//! and the capacity service.
//!
//! Cap policy enforced by the service layer (resolution caps from the spec):
//!
//! * Plants:           50 total active enterprise-wide.
//! * Warehouses:       20 per plant.
//! * Production lines: 100 per plant.
//! * Shifts:           3 active assignments per work center per date.
//!
//! Each handler is RBAC-guarded against `(Domain::Org, Action::*)`.

use actix_web::{delete, get, post, put, web, HttpResponse};
use chrono::{NaiveDate, Utc};
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_common::pagination::{
    BulkOpResult, BulkRowError, PageParams, PageResponse, PaginationLimits,
};
use mrp_storage::models::org::{
    BinLocation, NewBinLocation, NewPlant, NewProductionLine, NewShift, NewWarehouse,
    NewWorkCenter, NewWorkCenterShift, Plant, ProductionLine, Shift, Warehouse, WorkCenter,
};
use mrp_storage::repos::org as org_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use validator::Validate;

use crate::middleware::{plant_for_warehouse, plant_for_work_center, require_plant_access, Principal};
use crate::AppState;

const MAX_PLANTS: i64 = 50;
const MAX_WAREHOUSES_PER_PLANT: i64 = 20;
const MAX_LINES_PER_PLANT: i64 = 100;
const MAX_SHIFTS_PER_DAY: i64 = 3;

// ============================================================================
// Request / response DTOs
// ============================================================================

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreatePlantRequest {
    /// Plant code, uppercase letters/digits/_/-, 2-32 chars.
    #[validate(length(min = 2, max = 32))]
    pub code: String,
    #[validate(length(min = 1, max = 200))]
    pub name: String,
    #[validate(length(max = 1000))]
    pub description: Option<String>,
    /// IANA timezone string (default UTC).
    #[validate(length(max = 64))]
    pub timezone: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct UpdatePlantRequest {
    #[validate(length(min = 1, max = 200))]
    pub name: Option<String>,
    #[validate(length(max = 1000))]
    pub description: Option<String>,
    #[validate(length(max = 64))]
    pub timezone: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateWarehouseRequest {
    pub plant_id: i64,
    #[validate(length(min = 2, max = 32))]
    pub code: String,
    #[validate(length(min = 1, max = 200))]
    pub name: String,
    #[validate(length(max = 1000))]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateBinLocationRequest {
    pub warehouse_id: i64,
    #[validate(length(min = 1, max = 16))]
    pub aisle: String,
    #[validate(length(min = 1, max = 16))]
    pub rack: String,
    #[validate(length(min = 1, max = 16))]
    pub bin: String,
    #[validate(length(max = 1000))]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateProductionLineRequest {
    pub plant_id: i64,
    #[validate(length(min = 2, max = 32))]
    pub code: String,
    #[validate(length(min = 1, max = 200))]
    pub name: String,
    #[validate(length(max = 1000))]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateWorkCenterRequest {
    pub production_line_id: i64,
    #[validate(length(min = 2, max = 32))]
    pub code: String,
    #[validate(length(min = 1, max = 200))]
    pub name: String,
    #[validate(length(max = 1000))]
    pub description: Option<String>,
    /// Hourly absorption rate for direct labour. USD with 4-decimal precision.
    pub labour_rate_per_hour: Option<Decimal>,
    /// Hourly absorption rate for overhead. USD with 4-decimal precision.
    pub overhead_rate_per_hour: Option<Decimal>,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct CreateShiftRequest {
    pub plant_id: i64,
    #[validate(length(min = 2, max = 32))]
    pub code: String,
    #[validate(length(min = 1, max = 200))]
    pub name: String,
    /// Start time as minutes after local midnight (0..1440).
    #[validate(range(min = 0, max = 1439))]
    pub start_minute: i32,
    /// End time as minutes after local midnight (0..1440). Wrap (end <
    /// start) is permitted and represents an overnight shift.
    #[validate(range(min = 0, max = 1439))]
    pub end_minute: i32,
}

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct AssignShiftRequest {
    pub shift_id: i64,
    /// Capacity factor 0..n, e.g. 0.5 = half a crew, 2.0 = two crews in parallel.
    /// Defaults to 1.0.
    pub capacity_factor: Option<Decimal>,
    /// First date the assignment is effective (inclusive). Format `MM/DD/YYYY`
    /// or ISO `YYYY-MM-DD`.
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_from: NaiveDate,
    /// Last date the assignment is effective (inclusive). `null` means open-ended.
    #[serde(with = "mrp_common::datetime::date_opt", default)]
    pub effective_to: Option<NaiveDate>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlantView {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub timezone: String,
    pub is_active: bool,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: chrono::DateTime<Utc>,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub updated_at: chrono::DateTime<Utc>,
    pub version: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WarehouseView {
    pub id: i64,
    pub plant_id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub is_active: bool,
    pub version: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BinLocationView {
    pub id: i64,
    pub warehouse_id: i64,
    pub aisle: String,
    pub rack: String,
    pub bin: String,
    pub description: String,
    pub is_active: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProductionLineView {
    pub id: i64,
    pub plant_id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub is_active: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WorkCenterView {
    pub id: i64,
    pub production_line_id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub labour_rate_per_hour: Decimal,
    pub overhead_rate_per_hour: Decimal,
    pub is_active: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ShiftView {
    pub id: i64,
    pub plant_id: i64,
    pub code: String,
    pub name: String,
    pub start_minute: i32,
    pub end_minute: i32,
    /// Net working duration in minutes; correctly handles overnight wrap.
    pub duration_minutes: i32,
    pub is_active: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CapacityDay {
    /// `MM/DD/YYYY`.
    #[serde(with = "mrp_common::datetime::date")]
    pub date: NaiveDate,
    pub available_minutes: i64,
    pub available_hours: Decimal,
    pub planned_minutes: i64,
    pub planned_hours: Decimal,
    /// 0..100. Planned / available × 100 (0 when available == 0).
    pub load_pct: Decimal,
    /// True when `load_pct > 90` per the resolution. Phase 3 ships with
    /// `planned_minutes = 0` because no planning data exists yet; once
    /// Phase 6 lands, `planned_minutes` becomes the routing/operation total.
    pub overallocated: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CapacityReport {
    pub work_center_id: i64,
    pub days: Vec<CapacityDay>,
    pub total_available_minutes: i64,
    pub total_planned_minutes: i64,
    pub aggregate_load_pct: Decimal,
    pub aggregate_overallocated: bool,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct CapacityQuery {
    /// Inclusive start date (`MM/DD/YYYY` or `YYYY-MM-DD`).
    #[serde(with = "mrp_common::datetime::date")]
    pub from: NaiveDate,
    /// Inclusive end date.
    #[serde(with = "mrp_common::datetime::date")]
    pub to: NaiveDate,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct PlantFilter {
    pub plant_id: Option<i64>,
    #[serde(default = "default_page_num")]
    pub page: u32,
    #[serde(default = "default_page_size")]
    pub size: u32,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct WarehouseFilter {
    pub warehouse_id: Option<i64>,
    #[serde(default = "default_page_num")]
    pub page: u32,
    #[serde(default = "default_page_size")]
    pub size: u32,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct LineFilter {
    pub production_line_id: Option<i64>,
    #[serde(default = "default_page_num")]
    pub page: u32,
    #[serde(default = "default_page_size")]
    pub size: u32,
}

fn default_page_num() -> u32 { 1 }
fn default_page_size() -> u32 { mrp_common::pagination::DEFAULT_PAGE_SIZE }

// ============================================================================
// Plants
// ============================================================================

#[utoipa::path(
    post, path = "/plants", tag = "org",
    security(("bearer" = [])),
    request_body = CreatePlantRequest,
    responses(
        (status = 201, description = "Plant created.", body = PlantView),
        (status = 400, description = "Validation error.", body = mrp_common::error::ProblemDetails),
        (status = 403, description = "Missing org:write.", body = mrp_common::error::ProblemDetails),
        (status = 409, description = "Conflict: duplicate code or 50-plant cap exceeded.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/plants")]
pub async fn create_plant(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreatePlantRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    body.validate()?;
    validate_code(&body.code)?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let active = org_repo::count_plants(&mut conn).await.map_err(db_err)?;
    if active >= MAX_PLANTS {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!("plant cap reached ({MAX_PLANTS} active enterprise-wide)"),
        ));
    }
    let plant = org_repo::insert_plant(
        &mut conn,
        NewPlant {
            code: &body.code,
            name: &body.name,
            description: body.description.as_deref().unwrap_or(""),
            timezone: body.timezone.as_deref().unwrap_or("UTC"),
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;
    mrp_storage::repos::audit::record(
        &mut conn,
        mrp_storage::repos::audit::NewAuditEvent {
            actor_user_id: Some(principal.user_id),
            actor_label: None,
            table_name: "plants",
            record_pk: &plant.id.to_string(),
            action: "insert",
            before_data: None,
            after_data: Some(serde_json::json!({"code": plant.code})),
            request_id: None,
            ip_address: None,
        },
    )
    .await;
    Ok(HttpResponse::Created().json(plant_to_view(plant)))
}

#[utoipa::path(
    get, path = "/plants", tag = "org",
    security(("bearer" = [])),
    params(PageParams),
    responses((status = 200, description = "Paginated plants."))
)]
#[get("/plants")]
pub async fn list_plants(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let page = page.into_inner().resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = org_repo::list_plants(&mut conn, page.offset(), page.limit())
        .await
        .map_err(db_err)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(plant_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    get, path = "/plants/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Plant id")),
    responses(
        (status = 200, description = "Plant.", body = PlantView),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/plants/{id}")]
pub async fn get_plant(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let plant = org_repo::find_plant(&mut conn, id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::not_found("plant"))?;
    require_plant_access(&mut conn, &principal, plant.id).await?;
    Ok(HttpResponse::Ok().json(plant_to_view(plant)))
}

#[utoipa::path(
    put, path = "/plants/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Plant id")),
    request_body = UpdatePlantRequest,
    responses(
        (status = 200, description = "Updated.", body = PlantView),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[put("/plants/{id}")]
pub async fn update_plant(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<UpdatePlantRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    body.validate()?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    require_plant_access(&mut conn, &principal, id).await?;
    let updated = org_repo::update_plant(
        &mut conn,
        id,
        body.name.as_deref(),
        body.description.as_deref(),
        body.timezone.as_deref(),
        body.is_active,
        Some(principal.user_id),
        Utc::now(),
    )
    .await
    .map_err(db_err)?
    .ok_or_else(|| ApiError::not_found("plant"))?;
    Ok(HttpResponse::Ok().json(plant_to_view(updated)))
}

#[utoipa::path(
    delete, path = "/plants/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Plant id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/plants/{id}")]
pub async fn delete_plant(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Delete))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    require_plant_access(&mut conn, &principal, id).await?;
    let affected = org_repo::soft_delete_plant(&mut conn, id, Some(principal.user_id), Utc::now())
        .await
        .map_err(db_err)?;
    if affected == 0 {
        return Err(ApiError::not_found("plant"));
    }
    Ok(HttpResponse::NoContent().finish())
}

// ============================================================================
// Warehouses
// ============================================================================

#[utoipa::path(
    post, path = "/warehouses", tag = "org",
    security(("bearer" = [])),
    request_body = CreateWarehouseRequest,
    responses(
        (status = 201, description = "Warehouse created.", body = WarehouseView),
        (status = 409, description = "Plant cap (20 warehouses) reached.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/warehouses")]
pub async fn create_warehouse(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateWarehouseRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    body.validate()?;
    validate_code(&body.code)?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;

    let _plant = org_repo::find_plant(&mut conn, body.plant_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, format!("plant {} not found", body.plant_id)))?;
    require_plant_access(&mut conn, &principal, body.plant_id).await?;

    let count = org_repo::count_warehouses_for_plant(&mut conn, body.plant_id)
        .await
        .map_err(db_err)?;
    if count >= MAX_WAREHOUSES_PER_PLANT {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!(
                "warehouse cap reached for plant {} ({} per plant)",
                body.plant_id, MAX_WAREHOUSES_PER_PLANT
            ),
        ));
    }
    let row = org_repo::insert_warehouse(
        &mut conn,
        NewWarehouse {
            plant_id: body.plant_id,
            code: &body.code,
            name: &body.name,
            description: body.description.as_deref().unwrap_or(""),
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;
    Ok(HttpResponse::Created().json(warehouse_to_view(row)))
}

#[utoipa::path(
    get, path = "/warehouses", tag = "org",
    security(("bearer" = [])),
    params(PlantFilter),
    responses((status = 200, description = "Paginated warehouses."))
)]
#[get("/warehouses")]
pub async fn list_warehouses(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<PlantFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let q = q.into_inner();
    let page = PageParams { page: q.page, size: q.size }.resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = org_repo::list_warehouses(&mut conn, q.plant_id, page.offset(), page.limit())
        .await
        .map_err(db_err)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(warehouse_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    get, path = "/warehouses/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Warehouse id")),
    responses(
        (status = 200, description = "Warehouse.", body = WarehouseView),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/warehouses/{id}")]
pub async fn get_warehouse(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let row = org_repo::find_warehouse(&mut conn, id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::not_found("warehouse"))?;
    require_plant_access(&mut conn, &principal, row.plant_id).await?;
    Ok(HttpResponse::Ok().json(warehouse_to_view(row)))
}

#[utoipa::path(
    delete, path = "/warehouses/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Warehouse id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/warehouses/{id}")]
pub async fn delete_warehouse(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Delete))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let plant_id = plant_for_warehouse(&mut conn, id).await?;
    require_plant_access(&mut conn, &principal, plant_id).await?;
    let affected = org_repo::soft_delete_warehouse(&mut conn, id, Some(principal.user_id), Utc::now())
        .await
        .map_err(db_err)?;
    if affected == 0 {
        return Err(ApiError::not_found("warehouse"));
    }
    Ok(HttpResponse::NoContent().finish())
}

// ============================================================================
// Bin locations
// ============================================================================

#[utoipa::path(
    post, path = "/bin-locations", tag = "org",
    security(("bearer" = [])),
    request_body = CreateBinLocationRequest,
    responses(
        (status = 201, description = "Bin location created.", body = BinLocationView),
    )
)]
#[post("/bin-locations")]
pub async fn create_bin_location(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateBinLocationRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    body.validate()?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let w = org_repo::find_warehouse(&mut conn, body.warehouse_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "warehouse not found"))?;
    require_plant_access(&mut conn, &principal, w.plant_id).await?;
    let row = org_repo::insert_bin_location(
        &mut conn,
        NewBinLocation {
            warehouse_id: body.warehouse_id,
            aisle: &body.aisle,
            rack: &body.rack,
            bin: &body.bin,
            description: body.description.as_deref().unwrap_or(""),
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;
    Ok(HttpResponse::Created().json(bin_to_view(row)))
}

#[utoipa::path(
    get, path = "/bin-locations", tag = "org",
    security(("bearer" = [])),
    params(WarehouseFilter),
    responses((status = 200, description = "Paginated bin locations."))
)]
#[get("/bin-locations")]
pub async fn list_bin_locations(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<WarehouseFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let q = q.into_inner();
    let page = PageParams { page: q.page, size: q.size }.resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) =
        org_repo::list_bin_locations(&mut conn, q.warehouse_id, page.offset(), page.limit())
            .await
            .map_err(db_err)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(bin_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    delete, path = "/bin-locations/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Bin location id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/bin-locations/{id}")]
pub async fn delete_bin_location(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Delete))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let affected =
        org_repo::soft_delete_bin_location(&mut conn, id, Some(principal.user_id), Utc::now())
            .await
            .map_err(db_err)?;
    if affected == 0 {
        return Err(ApiError::not_found("bin location"));
    }
    Ok(HttpResponse::NoContent().finish())
}

// ============================================================================
// Production lines
// ============================================================================

#[utoipa::path(
    post, path = "/production-lines", tag = "org",
    security(("bearer" = [])),
    request_body = CreateProductionLineRequest,
    responses(
        (status = 201, description = "Production line created.", body = ProductionLineView),
        (status = 409, description = "Plant cap (100 lines) reached.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/production-lines")]
pub async fn create_production_line(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateProductionLineRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    body.validate()?;
    validate_code(&body.code)?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let _p = org_repo::find_plant(&mut conn, body.plant_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "plant not found"))?;
    require_plant_access(&mut conn, &principal, body.plant_id).await?;
    let count = org_repo::count_production_lines_for_plant(&mut conn, body.plant_id)
        .await
        .map_err(db_err)?;
    if count >= MAX_LINES_PER_PLANT {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!(
                "production-line cap reached for plant {} ({} per plant)",
                body.plant_id, MAX_LINES_PER_PLANT
            ),
        ));
    }
    let row = org_repo::insert_production_line(
        &mut conn,
        NewProductionLine {
            plant_id: body.plant_id,
            code: &body.code,
            name: &body.name,
            description: body.description.as_deref().unwrap_or(""),
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;
    Ok(HttpResponse::Created().json(line_to_view(row)))
}

#[utoipa::path(
    get, path = "/production-lines", tag = "org",
    security(("bearer" = [])),
    params(PlantFilter),
    responses((status = 200, description = "Paginated production lines."))
)]
#[get("/production-lines")]
pub async fn list_production_lines(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<PlantFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let q = q.into_inner();
    let page = PageParams { page: q.page, size: q.size }.resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) =
        org_repo::list_production_lines(&mut conn, q.plant_id, page.offset(), page.limit())
            .await
            .map_err(db_err)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(line_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    delete, path = "/production-lines/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Production line id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/production-lines/{id}")]
pub async fn delete_production_line(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Delete))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let affected = org_repo::soft_delete_production_line(
        &mut conn,
        id,
        Some(principal.user_id),
        Utc::now(),
    )
    .await
    .map_err(db_err)?;
    if affected == 0 {
        return Err(ApiError::not_found("production line"));
    }
    Ok(HttpResponse::NoContent().finish())
}

// ============================================================================
// Work centers
// ============================================================================

#[utoipa::path(
    post, path = "/work-centers", tag = "org",
    security(("bearer" = [])),
    request_body = CreateWorkCenterRequest,
    responses(
        (status = 201, description = "Work center created.", body = WorkCenterView),
    )
)]
#[post("/work-centers")]
pub async fn create_work_center(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateWorkCenterRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    body.validate()?;
    validate_code(&body.code)?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let line = org_repo::find_production_line(&mut conn, body.production_line_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "production line not found"))?;
    require_plant_access(&mut conn, &principal, line.plant_id).await?;

    let labour = body.labour_rate_per_hour.unwrap_or(Decimal::ZERO);
    let overhead = body.overhead_rate_per_hour.unwrap_or(Decimal::ZERO);
    if labour.is_sign_negative() || overhead.is_sign_negative() {
        return Err(ApiError::new(ErrorCode::Validation, "rates must be non-negative"));
    }

    let row = org_repo::insert_work_center(
        &mut conn,
        NewWorkCenter {
            production_line_id: body.production_line_id,
            code: &body.code,
            name: &body.name,
            description: body.description.as_deref().unwrap_or(""),
            labour_rate_per_hour: labour,
            overhead_rate_per_hour: overhead,
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;
    Ok(HttpResponse::Created().json(wc_to_view(row)))
}

#[utoipa::path(
    get, path = "/work-centers", tag = "org",
    security(("bearer" = [])),
    params(LineFilter),
    responses((status = 200, description = "Paginated work centers."))
)]
#[get("/work-centers")]
pub async fn list_work_centers(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<LineFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let q = q.into_inner();
    let page = PageParams { page: q.page, size: q.size }.resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = org_repo::list_work_centers(
        &mut conn,
        q.production_line_id,
        page.offset(),
        page.limit(),
    )
    .await
    .map_err(db_err)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(wc_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    delete, path = "/work-centers/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Work center id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/work-centers/{id}")]
pub async fn delete_work_center(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Delete))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let affected =
        org_repo::soft_delete_work_center(&mut conn, id, Some(principal.user_id), Utc::now())
            .await
            .map_err(db_err)?;
    if affected == 0 {
        return Err(ApiError::not_found("work center"));
    }
    Ok(HttpResponse::NoContent().finish())
}

// ============================================================================
// Shifts
// ============================================================================

#[utoipa::path(
    post, path = "/shifts", tag = "org",
    security(("bearer" = [])),
    request_body = CreateShiftRequest,
    responses(
        (status = 201, description = "Shift created.", body = ShiftView),
    )
)]
#[post("/shifts")]
pub async fn create_shift(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<CreateShiftRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    body.validate()?;
    validate_code(&body.code)?;
    if body.start_minute == body.end_minute {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "start_minute must differ from end_minute",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let _p = org_repo::find_plant(&mut conn, body.plant_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "plant not found"))?;
    require_plant_access(&mut conn, &principal, body.plant_id).await?;
    let row = org_repo::insert_shift(
        &mut conn,
        NewShift {
            plant_id: body.plant_id,
            code: &body.code,
            name: &body.name,
            start_minute: body.start_minute,
            end_minute: body.end_minute,
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;
    Ok(HttpResponse::Created().json(shift_to_view(row)))
}

#[utoipa::path(
    get, path = "/shifts", tag = "org",
    security(("bearer" = [])),
    params(PlantFilter),
    responses((status = 200, description = "Paginated shifts."))
)]
#[get("/shifts")]
pub async fn list_shifts(
    state: web::Data<AppState>,
    principal: Principal,
    q: web::Query<PlantFilter>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let q = q.into_inner();
    let page = PageParams { page: q.page, size: q.size }.resolve(PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = org_repo::list_shifts(&mut conn, q.plant_id, page.offset(), page.limit())
        .await
        .map_err(db_err)?;
    Ok(HttpResponse::Ok().json(PageResponse::new(
        rows.into_iter().map(shift_to_view).collect::<Vec<_>>(),
        &page,
        total,
    )))
}

#[utoipa::path(
    delete, path = "/shifts/{id}", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Shift id")),
    responses(
        (status = 204, description = "Soft-deleted."),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[delete("/shifts/{id}")]
pub async fn delete_shift(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Delete))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let affected = org_repo::soft_delete_shift(&mut conn, id, Some(principal.user_id), Utc::now())
        .await
        .map_err(db_err)?;
    if affected == 0 {
        return Err(ApiError::not_found("shift"));
    }
    Ok(HttpResponse::NoContent().finish())
}

// ============================================================================
// Work-center shift assignments + capacity service
// ============================================================================

#[utoipa::path(
    post, path = "/work-centers/{id}/shifts", tag = "org",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Work center id")),
    request_body = AssignShiftRequest,
    responses(
        (status = 201, description = "Shift assigned."),
        (status = 409, description = "Cap reached: 3 active shifts per day per work center.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/work-centers/{id}/shifts")]
pub async fn assign_shift(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    body: web::Json<AssignShiftRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Configure))?;
    let work_center_id = path.into_inner();
    let body = body.into_inner();
    if let Some(to) = body.effective_to {
        if to < body.effective_from {
            return Err(ApiError::new(
                ErrorCode::Validation,
                "effective_to must be >= effective_from",
            ));
        }
    }
    let capacity_factor = body.capacity_factor.unwrap_or(Decimal::ONE);
    if capacity_factor.is_sign_negative() {
        return Err(ApiError::new(ErrorCode::Validation, "capacity_factor must be >= 0"));
    }

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let _wc = org_repo::find_work_center(&mut conn, work_center_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::not_found("work center"))?;
    let wc_plant = plant_for_work_center(&mut conn, work_center_id).await?;
    require_plant_access(&mut conn, &principal, wc_plant).await?;
    let _s = org_repo::find_shift(&mut conn, body.shift_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "shift not found"))?;

    // Enforce 3-per-day cap relative to the assignment's start date. The
    // service-layer guard avoids a more expensive constraint check at the
    // DB; the unique index on (wc, shift, effective_from) catches outright
    // duplicates.
    let count =
        org_repo::count_active_shift_assignments(&mut conn, work_center_id, body.effective_from)
            .await
            .map_err(db_err)?;
    if count >= MAX_SHIFTS_PER_DAY {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!(
                "shift cap reached: {MAX_SHIFTS_PER_DAY} active assignments per work center per day"
            ),
        ));
    }

    let row = org_repo::insert_work_center_shift(
        &mut conn,
        NewWorkCenterShift {
            work_center_id,
            shift_id: body.shift_id,
            capacity_factor,
            effective_from: body.effective_from,
            effective_to: body.effective_to,
        },
    )
    .await
    .map_err(translate_unique)?;
    Ok(HttpResponse::Created().json(serde_json::json!({
        "id": row.id,
        "work_center_id": row.work_center_id,
        "shift_id": row.shift_id,
        "capacity_factor": row.capacity_factor,
        "effective_from": mrp_common::datetime::render_date(row.effective_from),
        "effective_to": row.effective_to.map(mrp_common::datetime::render_date),
    })))
}

#[utoipa::path(
    get, path = "/work-centers/{id}/capacity", tag = "org",
    security(("bearer" = [])),
    params(
        ("id" = i64, Path, description = "Work center id"),
        CapacityQuery,
    ),
    responses(
        (status = 200, description = "Capacity per day in the requested range.", body = CapacityReport),
        (status = 404, description = "Work center not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/work-centers/{id}/capacity")]
pub async fn work_center_capacity(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
    query: web::Query<CapacityQuery>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Read))?;
    let work_center_id = path.into_inner();
    let q = query.into_inner();
    if q.to < q.from {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "'to' must be >= 'from'",
        ));
    }
    // Cap horizon to 366 days to keep the response bounded.
    let span = (q.to - q.from).num_days();
    if span > 366 {
        return Err(ApiError::new(
            ErrorCode::OutOfRange,
            "capacity query span must be <= 366 days",
        ));
    }

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let _wc = org_repo::find_work_center(&mut conn, work_center_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::not_found("work center"))?;
    let wc_plant = plant_for_work_center(&mut conn, work_center_id).await?;
    require_plant_access(&mut conn, &principal, wc_plant).await?;

    let mut days = Vec::with_capacity((span + 1) as usize);
    let mut total_avail: i64 = 0;
    let mut total_planned: i64 = 0;
    let mut date = q.from;
    while date <= q.to {
        let assignments = org_repo::shifts_for_work_center_on_date(&mut conn, work_center_id, date)
            .await
            .map_err(db_err)?;
        let mut avail_minutes: Decimal = Decimal::ZERO;
        for (assignment, shift) in assignments {
            let net = shift_duration_minutes(shift.start_minute, shift.end_minute);
            avail_minutes += Decimal::from(net) * assignment.capacity_factor;
        }
        let avail_int = decimal_floor_to_i64(avail_minutes);
        // Phase 3 has no planning surface yet — `planned_minutes` is always
        // zero until Phase 6 introduces routing operations.
        let planned: i64 = 0;
        let load_pct = if avail_int > 0 {
            (Decimal::from(planned) * Decimal::from(100i64)) / Decimal::from(avail_int)
        } else {
            Decimal::ZERO
        };
        let overallocated = load_pct > Decimal::from(90i64);
        days.push(CapacityDay {
            date,
            available_minutes: avail_int,
            available_hours: minutes_to_hours(avail_int),
            planned_minutes: planned,
            planned_hours: minutes_to_hours(planned),
            load_pct,
            overallocated,
        });
        total_avail += avail_int;
        total_planned += planned;
        date = date.succ_opt().expect("date overflow");
    }

    let aggregate_load = if total_avail > 0 {
        (Decimal::from(total_planned) * Decimal::from(100i64)) / Decimal::from(total_avail)
    } else {
        Decimal::ZERO
    };
    let aggregate_over = aggregate_load > Decimal::from(90i64);

    Ok(HttpResponse::Ok().json(CapacityReport {
        work_center_id,
        days,
        total_available_minutes: total_avail,
        total_planned_minutes: total_planned,
        aggregate_load_pct: aggregate_load,
        aggregate_overallocated: aggregate_over,
    }))
}

// ============================================================================
// Helpers
// ============================================================================

fn shift_duration_minutes(start: i32, end: i32) -> i64 {
    // Wrap allowed: e.g. 22:00 -> 06:00 = 8 hours.
    let diff = if end > start { end - start } else { (1440 - start) + end };
    diff.max(0) as i64
}

fn minutes_to_hours(m: i64) -> Decimal {
    let dec = Decimal::from(m);
    let sixty = Decimal::from(60);
    (dec / sixty).round_dp(4)
}

fn decimal_floor_to_i64(d: Decimal) -> i64 {
    d.trunc().mantissa() as i64
}

fn validate_code(code: &str) -> Result<(), ApiError> {
    use once_cell::sync::Lazy;
    static RE: Lazy<regex::Regex> =
        Lazy::new(|| regex::Regex::new(r"^[A-Z][A-Z0-9_-]{1,31}$").expect("static regex"));
    if !RE.is_match(code) {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "code must match ^[A-Z][A-Z0-9_-]{1,31}$ (uppercase start, 2-32 chars)",
        ));
    }
    Ok(())
}

fn plant_to_view(p: Plant) -> PlantView {
    PlantView {
        id: p.id,
        code: p.code,
        name: p.name,
        description: p.description,
        timezone: p.timezone,
        is_active: p.is_active,
        created_at: p.created_at,
        updated_at: p.updated_at,
        version: p.version,
    }
}

fn warehouse_to_view(w: Warehouse) -> WarehouseView {
    WarehouseView {
        id: w.id,
        plant_id: w.plant_id,
        code: w.code,
        name: w.name,
        description: w.description,
        is_active: w.is_active,
        version: w.version,
    }
}

fn bin_to_view(b: BinLocation) -> BinLocationView {
    BinLocationView {
        id: b.id,
        warehouse_id: b.warehouse_id,
        aisle: b.aisle,
        rack: b.rack,
        bin: b.bin,
        description: b.description,
        is_active: b.is_active,
    }
}

fn line_to_view(l: ProductionLine) -> ProductionLineView {
    ProductionLineView {
        id: l.id,
        plant_id: l.plant_id,
        code: l.code,
        name: l.name,
        description: l.description,
        is_active: l.is_active,
    }
}

fn wc_to_view(w: WorkCenter) -> WorkCenterView {
    WorkCenterView {
        id: w.id,
        production_line_id: w.production_line_id,
        code: w.code,
        name: w.name,
        description: w.description,
        labour_rate_per_hour: w.labour_rate_per_hour,
        overhead_rate_per_hour: w.overhead_rate_per_hour,
        is_active: w.is_active,
    }
}

fn shift_to_view(s: Shift) -> ShiftView {
    let duration_minutes = shift_duration_minutes(s.start_minute, s.end_minute) as i32;
    ShiftView {
        id: s.id,
        plant_id: s.plant_id,
        code: s.code,
        name: s.name,
        start_minute: s.start_minute,
        end_minute: s.end_minute,
        duration_minutes,
        is_active: s.is_active,
    }
}

fn db_err(e: diesel::result::Error) -> ApiError {
    ApiError::from(e)
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

fn translate_unique(e: diesel::result::Error) -> ApiError {
    ApiError::from(e)
}

#[cfg(test)]
mod unit_tests {
    //! Pure-function coverage for the org-domain validators and view
    //! mappers. These tests are intentionally narrow — they assert each
    //! branch of `validate_code` and the helpers that compose view
    //! payloads, so refactors that change one mapping cannot silently
    //! reshape the public response.
    use super::*;

    #[test]
    fn validate_code_accepts_uppercase_starting_with_letter() {
        for code in ["AB", "A1", "A_1", "A-1", "PLANT01", "X_Y-Z"] {
            assert!(validate_code(code).is_ok(), "expected accept: {code}");
        }
    }

    #[test]
    fn validate_code_rejects_invalid_shapes() {
        for code in [
            "",       // empty
            "A",      // too short
            "1AB",    // starts with digit
            "ab",     // lowercase start
            "AB CD",  // space
            "AB.CD",  // disallowed char
        ] {
            assert!(validate_code(code).is_err(), "expected reject: {code}");
        }
        // overlength (>32) is rejected too.
        let too_long: String = std::iter::repeat('A').take(33).collect();
        assert!(validate_code(&too_long).is_err());
    }

    #[test]
    fn bulk_status_maps_outcomes() {
        let all_ok = BulkOpResult {
            requested: 1,
            succeeded: 1,
            failed: 0,
            created_ids: vec![1],
            errors: vec![],
        };
        assert_eq!(bulk_status(&all_ok).as_u16(), 201);
        let mixed = BulkOpResult {
            requested: 2,
            succeeded: 1,
            failed: 1,
            created_ids: vec![1],
            errors: vec![BulkRowError {
                index: 1,
                code: "validation".into(),
                message: "x".into(),
            }],
        };
        assert_eq!(bulk_status(&mixed).as_u16(), 207);
        let none_ok = BulkOpResult {
            requested: 1,
            succeeded: 0,
            failed: 1,
            created_ids: vec![],
            errors: vec![BulkRowError {
                index: 0,
                code: "forbidden".into(),
                message: "x".into(),
            }],
        };
        assert_eq!(bulk_status(&none_ok).as_u16(), 400);
    }

    #[test]
    fn bulk_row_error_uses_apierror_code_and_detail() {
        let err = ApiError::new(ErrorCode::Forbidden, "scope");
        let row = bulk_row_error(3, err);
        assert_eq!(row.index, 3);
        assert_eq!(row.code, "forbidden");
        assert_eq!(row.message, "scope");
    }
}

// ============================================================================
// Bulk org-domain creates — warehouses, production lines.
//
// Same partial-success contract as the catalog bulk endpoints (201 / 207 /
// 400 / 413, see `docs/bulk_endpoints.md`). Plant-scope is enforced
// per-row so a mixed-plant payload only inserts rows for plants the
// principal is authorised on; out-of-scope rows surface as a
// `forbidden` error in the per-row error list.
// ============================================================================

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkWarehousesRequest {
    pub warehouses: Vec<CreateWarehouseRequest>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkProductionLinesRequest {
    pub production_lines: Vec<CreateProductionLineRequest>,
}

fn bulk_status(result: &BulkOpResult) -> actix_web::http::StatusCode {
    actix_web::http::StatusCode::from_u16(result.http_status()).expect("valid bulk status")
}

fn bulk_row_error(index: usize, e: ApiError) -> BulkRowError {
    BulkRowError {
        index,
        code: e.code.as_str().to_string(),
        message: e.detail,
    }
}

#[utoipa::path(
    post, path = "/warehouses/bulk", tag = "org",
    security(("bearer" = [])),
    request_body = BulkWarehousesRequest,
    responses(
        (status = 201, description = "All warehouses created.", body = BulkOpResult),
        (status = 207, description = "Partial success.", body = BulkOpResult),
        (status = 400, description = "Every row failed.", body = BulkOpResult),
        (status = 413, description = "Bulk request exceeds the per-call cap.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/warehouses/bulk")]
pub async fn bulk_create_warehouses(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<BulkWarehousesRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    let payload = body.into_inner();
    mrp_common::pagination::validate_bulk_size("warehouses", payload.warehouses.len())?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let mut result = BulkOpResult {
        requested: payload.warehouses.len(),
        succeeded: 0,
        failed: 0,
        created_ids: Vec::new(),
        errors: Vec::new(),
    };
    for (idx, req) in payload.warehouses.into_iter().enumerate() {
        match bulk_insert_warehouse(&mut conn, &principal, req).await {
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

async fn bulk_insert_warehouse(
    conn: &mut diesel_async::AsyncPgConnection,
    principal: &Principal,
    req: CreateWarehouseRequest,
) -> Result<i64, ApiError> {
    req.validate()?;
    validate_code(&req.code)?;
    let _plant = org_repo::find_plant(conn, req.plant_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, format!("plant {} not found", req.plant_id)))?;
    require_plant_access(conn, principal, req.plant_id).await?;
    let count = org_repo::count_warehouses_for_plant(conn, req.plant_id)
        .await
        .map_err(db_err)?;
    if count >= MAX_WAREHOUSES_PER_PLANT {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!(
                "warehouse cap reached for plant {} ({} per plant)",
                req.plant_id, MAX_WAREHOUSES_PER_PLANT
            ),
        ));
    }
    let row = org_repo::insert_warehouse(
        conn,
        NewWarehouse {
            plant_id: req.plant_id,
            code: &req.code,
            name: &req.name,
            description: req.description.as_deref().unwrap_or(""),
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;
    Ok(row.id)
}

#[utoipa::path(
    post, path = "/production-lines/bulk", tag = "org",
    security(("bearer" = [])),
    request_body = BulkProductionLinesRequest,
    responses(
        (status = 201, description = "All production lines created.", body = BulkOpResult),
        (status = 207, description = "Partial success.", body = BulkOpResult),
        (status = 400, description = "Every row failed.", body = BulkOpResult),
        (status = 413, description = "Bulk request exceeds the per-call cap.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/production-lines/bulk")]
pub async fn bulk_create_production_lines(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<BulkProductionLinesRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Org, Action::Write))?;
    let payload = body.into_inner();
    mrp_common::pagination::validate_bulk_size(
        "production-lines",
        payload.production_lines.len(),
    )?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let mut result = BulkOpResult {
        requested: payload.production_lines.len(),
        succeeded: 0,
        failed: 0,
        created_ids: Vec::new(),
        errors: Vec::new(),
    };
    for (idx, req) in payload.production_lines.into_iter().enumerate() {
        match bulk_insert_production_line(&mut conn, &principal, req).await {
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

async fn bulk_insert_production_line(
    conn: &mut diesel_async::AsyncPgConnection,
    principal: &Principal,
    req: CreateProductionLineRequest,
) -> Result<i64, ApiError> {
    req.validate()?;
    validate_code(&req.code)?;
    let _p = org_repo::find_plant(conn, req.plant_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| ApiError::new(ErrorCode::Validation, "plant not found"))?;
    require_plant_access(conn, principal, req.plant_id).await?;
    let count = org_repo::count_production_lines_for_plant(conn, req.plant_id)
        .await
        .map_err(db_err)?;
    if count >= MAX_LINES_PER_PLANT {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!(
                "production-line cap reached for plant {} ({} per plant)",
                req.plant_id, MAX_LINES_PER_PLANT
            ),
        ));
    }
    let row = org_repo::insert_production_line(
        conn,
        NewProductionLine {
            plant_id: req.plant_id,
            code: &req.code,
            name: &req.name,
            description: req.description.as_deref().unwrap_or(""),
            is_active: true,
            created_by: Some(principal.user_id),
        },
    )
    .await
    .map_err(translate_unique)?;
    Ok(row.id)
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(create_plant)
        .service(list_plants)
        .service(get_plant)
        .service(update_plant)
        .service(delete_plant)
        .service(create_warehouse)
        .service(list_warehouses)
        .service(get_warehouse)
        .service(delete_warehouse)
        .service(create_bin_location)
        .service(list_bin_locations)
        .service(delete_bin_location)
        .service(create_production_line)
        .service(list_production_lines)
        .service(delete_production_line)
        .service(create_work_center)
        .service(list_work_centers)
        .service(delete_work_center)
        .service(create_shift)
        .service(list_shifts)
        .service(delete_shift)
        .service(assign_shift)
        .service(work_center_capacity)
        .service(bulk_create_warehouses)
        .service(bulk_create_production_lines);
}
