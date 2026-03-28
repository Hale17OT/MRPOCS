//! Production repos.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use rust_decimal::Decimal;

use crate::models::production::*;
use crate::schema::{material_issues, production_completions, production_orders};

pub async fn insert_order(
    conn: &mut AsyncPgConnection,
    o: NewProductionOrder<'_>,
) -> QueryResult<ProductionOrder> {
    diesel::insert_into(production_orders::table)
        .values(&o)
        .returning(ProductionOrder::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_order(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<ProductionOrder>> {
    production_orders::table
        .filter(production_orders::id.eq(id))
        .select(ProductionOrder::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn set_order_status(
    conn: &mut AsyncPgConnection,
    id: i64,
    expected: &str,
    new_status: &str,
    released_by: Option<i64>,
    released_at: Option<DateTime<Utc>>,
    completed_at: Option<DateTime<Utc>>,
    at: DateTime<Utc>,
) -> QueryResult<Option<ProductionOrder>> {
    diesel::update(
        production_orders::table
            .filter(production_orders::id.eq(id))
            .filter(production_orders::status.eq(expected)),
    )
    .set((
        production_orders::status.eq(new_status.to_string()),
        production_orders::released_by.eq(released_by),
        production_orders::released_at.eq(released_at),
        production_orders::completed_at.eq(completed_at),
        production_orders::updated_at.eq(at),
    ))
    .returning(ProductionOrder::as_returning())
    .get_result(conn)
    .await
    .optional()
}

pub async fn add_quantity_completed(
    conn: &mut AsyncPgConnection,
    id: i64,
    delta: Decimal,
) -> QueryResult<ProductionOrder> {
    diesel::update(production_orders::table.filter(production_orders::id.eq(id)))
        .set(production_orders::quantity_completed.eq(production_orders::quantity_completed + delta))
        .returning(ProductionOrder::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_issue(
    conn: &mut AsyncPgConnection,
    i: NewMaterialIssue,
) -> QueryResult<MaterialIssue> {
    diesel::insert_into(material_issues::table)
        .values(&i)
        .returning(MaterialIssue::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_completion(
    conn: &mut AsyncPgConnection,
    c: NewProductionCompletion<'_>,
) -> QueryResult<ProductionCompletion> {
    diesel::insert_into(production_completions::table)
        .values(&c)
        .returning(ProductionCompletion::as_returning())
        .get_result(conn)
        .await
}
