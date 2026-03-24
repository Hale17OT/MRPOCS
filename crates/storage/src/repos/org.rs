//! Repository functions for org master data.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::models::org::*;
use crate::schema::{
    bin_locations, plants, production_lines, shifts, warehouses, work_center_shifts, work_centers,
};

// --------------------------------------------------------------------------
// Plants
// --------------------------------------------------------------------------

pub async fn count_plants(conn: &mut AsyncPgConnection) -> QueryResult<i64> {
    plants::table
        .filter(plants::deleted_at.is_null())
        .select(count_star())
        .first(conn)
        .await
}

pub async fn insert_plant(conn: &mut AsyncPgConnection, p: NewPlant<'_>) -> QueryResult<Plant> {
    diesel::insert_into(plants::table)
        .values(&p)
        .returning(Plant::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_plants(
    conn: &mut AsyncPgConnection,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<Plant>, i64)> {
    let items = plants::table
        .filter(plants::deleted_at.is_null())
        .order(plants::code.asc())
        .offset(offset)
        .limit(limit)
        .select(Plant::as_select())
        .load(conn)
        .await?;
    let total = count_plants(conn).await?;
    Ok((items, total))
}

pub async fn find_plant(conn: &mut AsyncPgConnection, id: i64) -> QueryResult<Option<Plant>> {
    plants::table
        .filter(plants::deleted_at.is_null())
        .filter(plants::id.eq(id))
        .select(Plant::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn update_plant(
    conn: &mut AsyncPgConnection,
    id: i64,
    name: Option<&str>,
    description: Option<&str>,
    timezone: Option<&str>,
    is_active: Option<bool>,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<Option<Plant>> {
    // Build a single UPDATE that always bumps updated_at, updated_by, and
    // version. Fields supplied as `Some` are applied; `None` leaves them.
    diesel::update(plants::table.filter(plants::id.eq(id)).filter(plants::deleted_at.is_null()))
        .set((
            name.map(|v| plants::name.eq(v.to_string())),
            description.map(|v| plants::description.eq(v.to_string())),
            timezone.map(|v| plants::timezone.eq(v.to_string())),
            is_active.map(|v| plants::is_active.eq(v)),
            plants::updated_at.eq(at),
            plants::updated_by.eq(by),
            plants::version.eq(plants::version + 1),
        ))
        .returning(Plant::as_returning())
        .get_result(conn)
        .await
        .optional()
}

pub async fn soft_delete_plant(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(plants::table.filter(plants::id.eq(id)).filter(plants::deleted_at.is_null()))
        .set((
            plants::deleted_at.eq(at),
            plants::is_active.eq(false),
            plants::updated_at.eq(at),
            plants::updated_by.eq(by),
        ))
        .execute(conn)
        .await
}

// --------------------------------------------------------------------------
// Warehouses
// --------------------------------------------------------------------------

pub async fn count_warehouses_for_plant(
    conn: &mut AsyncPgConnection,
    plant_id: i64,
) -> QueryResult<i64> {
    warehouses::table
        .filter(warehouses::plant_id.eq(plant_id))
        .filter(warehouses::deleted_at.is_null())
        .select(count_star())
        .first(conn)
        .await
}

pub async fn insert_warehouse(
    conn: &mut AsyncPgConnection,
    w: NewWarehouse<'_>,
) -> QueryResult<Warehouse> {
    diesel::insert_into(warehouses::table)
        .values(&w)
        .returning(Warehouse::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_warehouses(
    conn: &mut AsyncPgConnection,
    plant_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<Warehouse>, i64)> {
    let mut q = warehouses::table.into_boxed();
    let mut cq = warehouses::table.into_boxed();
    q = q.filter(warehouses::deleted_at.is_null());
    cq = cq.filter(warehouses::deleted_at.is_null());
    if let Some(p) = plant_id {
        q = q.filter(warehouses::plant_id.eq(p));
        cq = cq.filter(warehouses::plant_id.eq(p));
    }
    let items = q
        .order((warehouses::plant_id.asc(), warehouses::code.asc()))
        .offset(offset)
        .limit(limit)
        .select(Warehouse::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((items, total))
}

pub async fn find_warehouse(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<Warehouse>> {
    warehouses::table
        .filter(warehouses::deleted_at.is_null())
        .filter(warehouses::id.eq(id))
        .select(Warehouse::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn soft_delete_warehouse(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        warehouses::table
            .filter(warehouses::id.eq(id))
            .filter(warehouses::deleted_at.is_null()),
    )
    .set((
        warehouses::deleted_at.eq(at),
        warehouses::is_active.eq(false),
        warehouses::updated_at.eq(at),
        warehouses::updated_by.eq(by),
    ))
    .execute(conn)
    .await
}

// --------------------------------------------------------------------------
// Bin locations
// --------------------------------------------------------------------------

pub async fn insert_bin_location(
    conn: &mut AsyncPgConnection,
    b: NewBinLocation<'_>,
) -> QueryResult<BinLocation> {
    diesel::insert_into(bin_locations::table)
        .values(&b)
        .returning(BinLocation::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_bin_locations(
    conn: &mut AsyncPgConnection,
    warehouse_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<BinLocation>, i64)> {
    let mut q = bin_locations::table.into_boxed();
    let mut cq = bin_locations::table.into_boxed();
    q = q.filter(bin_locations::deleted_at.is_null());
    cq = cq.filter(bin_locations::deleted_at.is_null());
    if let Some(w) = warehouse_id {
        q = q.filter(bin_locations::warehouse_id.eq(w));
        cq = cq.filter(bin_locations::warehouse_id.eq(w));
    }
    let items = q
        .order((
            bin_locations::warehouse_id.asc(),
            bin_locations::aisle.asc(),
            bin_locations::rack.asc(),
            bin_locations::bin.asc(),
        ))
        .offset(offset)
        .limit(limit)
        .select(BinLocation::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((items, total))
}

pub async fn soft_delete_bin_location(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        bin_locations::table
            .filter(bin_locations::id.eq(id))
            .filter(bin_locations::deleted_at.is_null()),
    )
    .set((
        bin_locations::deleted_at.eq(at),
        bin_locations::is_active.eq(false),
        bin_locations::updated_at.eq(at),
        bin_locations::updated_by.eq(by),
    ))
    .execute(conn)
    .await
}

// --------------------------------------------------------------------------
// Production lines
// --------------------------------------------------------------------------

pub async fn count_production_lines_for_plant(
    conn: &mut AsyncPgConnection,
    plant_id: i64,
) -> QueryResult<i64> {
    production_lines::table
        .filter(production_lines::plant_id.eq(plant_id))
        .filter(production_lines::deleted_at.is_null())
        .select(count_star())
        .first(conn)
        .await
}

pub async fn insert_production_line(
    conn: &mut AsyncPgConnection,
    p: NewProductionLine<'_>,
) -> QueryResult<ProductionLine> {
    diesel::insert_into(production_lines::table)
        .values(&p)
        .returning(ProductionLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_production_lines(
    conn: &mut AsyncPgConnection,
    plant_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<ProductionLine>, i64)> {
    let mut q = production_lines::table.into_boxed();
    let mut cq = production_lines::table.into_boxed();
    q = q.filter(production_lines::deleted_at.is_null());
    cq = cq.filter(production_lines::deleted_at.is_null());
    if let Some(p) = plant_id {
        q = q.filter(production_lines::plant_id.eq(p));
        cq = cq.filter(production_lines::plant_id.eq(p));
    }
    let items = q
        .order((production_lines::plant_id.asc(), production_lines::code.asc()))
        .offset(offset)
        .limit(limit)
        .select(ProductionLine::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((items, total))
}

pub async fn find_production_line(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<ProductionLine>> {
    production_lines::table
        .filter(production_lines::deleted_at.is_null())
        .filter(production_lines::id.eq(id))
        .select(ProductionLine::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn soft_delete_production_line(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        production_lines::table
            .filter(production_lines::id.eq(id))
            .filter(production_lines::deleted_at.is_null()),
    )
    .set((
        production_lines::deleted_at.eq(at),
        production_lines::is_active.eq(false),
        production_lines::updated_at.eq(at),
        production_lines::updated_by.eq(by),
    ))
    .execute(conn)
    .await
}

// --------------------------------------------------------------------------
// Work centers
// --------------------------------------------------------------------------

pub async fn insert_work_center(
    conn: &mut AsyncPgConnection,
    w: NewWorkCenter<'_>,
) -> QueryResult<WorkCenter> {
    diesel::insert_into(work_centers::table)
        .values(&w)
        .returning(WorkCenter::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_work_centers(
    conn: &mut AsyncPgConnection,
    production_line_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<WorkCenter>, i64)> {
    let mut q = work_centers::table.into_boxed();
    let mut cq = work_centers::table.into_boxed();
    q = q.filter(work_centers::deleted_at.is_null());
    cq = cq.filter(work_centers::deleted_at.is_null());
    if let Some(l) = production_line_id {
        q = q.filter(work_centers::production_line_id.eq(l));
        cq = cq.filter(work_centers::production_line_id.eq(l));
    }
    let items = q
        .order((work_centers::production_line_id.asc(), work_centers::code.asc()))
        .offset(offset)
        .limit(limit)
        .select(WorkCenter::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((items, total))
}

pub async fn find_work_center(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<WorkCenter>> {
    work_centers::table
        .filter(work_centers::deleted_at.is_null())
        .filter(work_centers::id.eq(id))
        .select(WorkCenter::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn soft_delete_work_center(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        work_centers::table
            .filter(work_centers::id.eq(id))
            .filter(work_centers::deleted_at.is_null()),
    )
    .set((
        work_centers::deleted_at.eq(at),
        work_centers::is_active.eq(false),
        work_centers::updated_at.eq(at),
        work_centers::updated_by.eq(by),
    ))
    .execute(conn)
    .await
}

// --------------------------------------------------------------------------
// Shifts
// --------------------------------------------------------------------------

pub async fn insert_shift(conn: &mut AsyncPgConnection, s: NewShift<'_>) -> QueryResult<Shift> {
    diesel::insert_into(shifts::table)
        .values(&s)
        .returning(Shift::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_shifts(
    conn: &mut AsyncPgConnection,
    plant_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<Shift>, i64)> {
    let mut q = shifts::table.into_boxed();
    let mut cq = shifts::table.into_boxed();
    q = q.filter(shifts::deleted_at.is_null());
    cq = cq.filter(shifts::deleted_at.is_null());
    if let Some(p) = plant_id {
        q = q.filter(shifts::plant_id.eq(p));
        cq = cq.filter(shifts::plant_id.eq(p));
    }
    let items = q
        .order((shifts::plant_id.asc(), shifts::start_minute.asc()))
        .offset(offset)
        .limit(limit)
        .select(Shift::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((items, total))
}

pub async fn find_shift(conn: &mut AsyncPgConnection, id: i64) -> QueryResult<Option<Shift>> {
    shifts::table
        .filter(shifts::deleted_at.is_null())
        .filter(shifts::id.eq(id))
        .select(Shift::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn soft_delete_shift(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        shifts::table.filter(shifts::id.eq(id)).filter(shifts::deleted_at.is_null()),
    )
    .set((
        shifts::deleted_at.eq(at),
        shifts::is_active.eq(false),
        shifts::updated_at.eq(at),
        shifts::updated_by.eq(by),
    ))
    .execute(conn)
    .await
}

// --------------------------------------------------------------------------
// Work-center shift assignments
// --------------------------------------------------------------------------

pub async fn insert_work_center_shift(
    conn: &mut AsyncPgConnection,
    a: NewWorkCenterShift,
) -> QueryResult<WorkCenterShift> {
    diesel::insert_into(work_center_shifts::table)
        .values(&a)
        .returning(WorkCenterShift::as_returning())
        .get_result(conn)
        .await
}

pub async fn count_active_shift_assignments(
    conn: &mut AsyncPgConnection,
    work_center_id: i64,
    on_date: NaiveDate,
) -> QueryResult<i64> {
    work_center_shifts::table
        .filter(work_center_shifts::work_center_id.eq(work_center_id))
        .filter(work_center_shifts::deleted_at.is_null())
        .filter(work_center_shifts::effective_from.le(on_date))
        .filter(
            work_center_shifts::effective_to
                .is_null()
                .or(work_center_shifts::effective_to.ge(on_date)),
        )
        .select(count_star())
        .first(conn)
        .await
}

pub async fn shifts_for_work_center_on_date(
    conn: &mut AsyncPgConnection,
    work_center_id: i64,
    on_date: NaiveDate,
) -> QueryResult<Vec<(WorkCenterShift, Shift)>> {
    work_center_shifts::table
        .inner_join(shifts::table.on(work_center_shifts::shift_id.eq(shifts::id)))
        .filter(work_center_shifts::work_center_id.eq(work_center_id))
        .filter(work_center_shifts::deleted_at.is_null())
        .filter(work_center_shifts::effective_from.le(on_date))
        .filter(
            work_center_shifts::effective_to
                .is_null()
                .or(work_center_shifts::effective_to.ge(on_date)),
        )
        .filter(shifts::deleted_at.is_null())
        .order(shifts::start_minute.asc())
        .select((WorkCenterShift::as_select(), Shift::as_select()))
        .load(conn)
        .await
}
