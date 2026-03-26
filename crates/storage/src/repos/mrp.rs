//! MRP repository helpers.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::models::mrp::*;
use crate::schema::{
    mrp_demand_inputs, mrp_exceptions, mrp_results, mrp_runs,
    planned_production_orders, planned_purchase_requisitions,
};

pub async fn insert_run(conn: &mut AsyncPgConnection, r: NewMrpRun<'_>) -> QueryResult<MrpRun> {
    diesel::insert_into(mrp_runs::table)
        .values(&r)
        .returning(MrpRun::as_returning())
        .get_result(conn)
        .await
}

pub async fn complete_run(
    conn: &mut AsyncPgConnection,
    run_id: i64,
    sku_count: i32,
    exception_count: i32,
    planned_order_count: i32,
    at: DateTime<Utc>,
) -> QueryResult<MrpRun> {
    diesel::update(mrp_runs::table.filter(mrp_runs::id.eq(run_id)))
        .set((
            mrp_runs::status.eq("Completed"),
            mrp_runs::completed_at.eq(at),
            mrp_runs::sku_count.eq(sku_count),
            mrp_runs::exception_count.eq(exception_count),
            mrp_runs::planned_order_count.eq(planned_order_count),
        ))
        .returning(MrpRun::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_run(conn: &mut AsyncPgConnection, id: i64) -> QueryResult<Option<MrpRun>> {
    mrp_runs::table
        .filter(mrp_runs::id.eq(id))
        .select(MrpRun::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn insert_demand(
    conn: &mut AsyncPgConnection,
    d: NewMrpDemandInput<'_>,
) -> QueryResult<MrpDemandInput> {
    diesel::insert_into(mrp_demand_inputs::table)
        .values(&d)
        .returning(MrpDemandInput::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_result(
    conn: &mut AsyncPgConnection,
    r: NewMrpResult<'_>,
) -> QueryResult<MrpResult> {
    diesel::insert_into(mrp_results::table)
        .values(&r)
        .returning(MrpResult::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_exception(
    conn: &mut AsyncPgConnection,
    e: NewMrpException<'_>,
) -> QueryResult<MrpException> {
    diesel::insert_into(mrp_exceptions::table)
        .values(&e)
        .returning(MrpException::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_exceptions(
    conn: &mut AsyncPgConnection,
    run_id: i64,
) -> QueryResult<Vec<MrpException>> {
    mrp_exceptions::table
        .filter(mrp_exceptions::run_id.eq(run_id))
        .order(mrp_exceptions::id.asc())
        .select(MrpException::as_select())
        .load(conn)
        .await
}

pub async fn list_results(
    conn: &mut AsyncPgConnection,
    run_id: i64,
) -> QueryResult<Vec<MrpResult>> {
    mrp_results::table
        .filter(mrp_results::run_id.eq(run_id))
        .order(mrp_results::explosion_depth.asc())
        .select(MrpResult::as_select())
        .load(conn)
        .await
}

pub async fn insert_planned_production(
    conn: &mut AsyncPgConnection,
    p: NewPlannedProductionOrder<'_>,
) -> QueryResult<PlannedProductionOrder> {
    diesel::insert_into(planned_production_orders::table)
        .values(&p)
        .returning(PlannedProductionOrder::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_planned_purchase(
    conn: &mut AsyncPgConnection,
    p: NewPlannedPurchaseRequisition<'_>,
) -> QueryResult<PlannedPurchaseRequisition> {
    diesel::insert_into(planned_purchase_requisitions::table)
        .values(&p)
        .returning(PlannedPurchaseRequisition::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_planned_production(
    conn: &mut AsyncPgConnection,
    run_id: i64,
) -> QueryResult<Vec<PlannedProductionOrder>> {
    planned_production_orders::table
        .filter(planned_production_orders::run_id.eq(run_id))
        .order(planned_production_orders::required_by.asc())
        .select(PlannedProductionOrder::as_select())
        .load(conn)
        .await
}

pub async fn list_planned_purchases(
    conn: &mut AsyncPgConnection,
    run_id: i64,
) -> QueryResult<Vec<PlannedPurchaseRequisition>> {
    planned_purchase_requisitions::table
        .filter(planned_purchase_requisitions::run_id.eq(run_id))
        .order(planned_purchase_requisitions::required_by.asc())
        .select(PlannedPurchaseRequisition::as_select())
        .load(conn)
        .await
}

pub async fn find_planned_production(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<PlannedProductionOrder>> {
    planned_production_orders::table
        .filter(planned_production_orders::id.eq(id))
        .select(PlannedProductionOrder::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn release_planned_production(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: i64,
    at: DateTime<Utc>,
) -> QueryResult<PlannedProductionOrder> {
    diesel::update(
        planned_production_orders::table
            .filter(planned_production_orders::id.eq(id))
            .filter(planned_production_orders::status.eq("Planned")),
    )
    .set((
        planned_production_orders::status.eq("Released"),
        planned_production_orders::released_at.eq(at),
        planned_production_orders::released_by.eq(by),
    ))
    .returning(PlannedProductionOrder::as_returning())
    .get_result(conn)
    .await
}

pub async fn release_planned_purchase(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: i64,
    at: DateTime<Utc>,
) -> QueryResult<PlannedPurchaseRequisition> {
    diesel::update(
        planned_purchase_requisitions::table
            .filter(planned_purchase_requisitions::id.eq(id))
            .filter(planned_purchase_requisitions::status.eq("Planned")),
    )
    .set((
        planned_purchase_requisitions::status.eq("Released"),
        planned_purchase_requisitions::released_at.eq(at),
        planned_purchase_requisitions::released_by.eq(by),
    ))
    .returning(PlannedPurchaseRequisition::as_returning())
    .get_result(conn)
    .await
}
