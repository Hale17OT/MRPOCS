//! Quality repos.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use rust_decimal::Decimal;

use crate::models::quality::*;
use crate::schema::{
    defect_codes, inspection_defects, inspection_plans, inspections, non_conformance_reports,
};

pub async fn upsert_defect_code(
    conn: &mut AsyncPgConnection,
    d: NewDefectCode<'_>,
) -> QueryResult<DefectCode> {
    diesel::insert_into(defect_codes::table)
        .values(&d)
        .on_conflict(defect_codes::code)
        .do_update()
        .set((
            defect_codes::description.eq(d.description.to_string()),
            defect_codes::severity.eq(d.severity.to_string()),
            defect_codes::is_active.eq(d.is_active),
        ))
        .returning(DefectCode::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_defect_code(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<DefectCode>> {
    defect_codes::table
        .filter(defect_codes::id.eq(id))
        .select(DefectCode::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn insert_plan(
    conn: &mut AsyncPgConnection,
    p: NewInspectionPlan<'_>,
) -> QueryResult<InspectionPlan> {
    diesel::insert_into(inspection_plans::table)
        .values(&p)
        .returning(InspectionPlan::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_plan(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<InspectionPlan>> {
    inspection_plans::table
        .filter(inspection_plans::id.eq(id))
        .select(InspectionPlan::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn insert_inspection(
    conn: &mut AsyncPgConnection,
    i: NewInspection<'_>,
) -> QueryResult<Inspection> {
    diesel::insert_into(inspections::table)
        .values(&i)
        .returning(Inspection::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_inspection_defect(
    conn: &mut AsyncPgConnection,
    d: NewInspectionDefect<'_>,
) -> QueryResult<InspectionDefect> {
    diesel::insert_into(inspection_defects::table)
        .values(&d)
        .returning(InspectionDefect::as_returning())
        .get_result(conn)
        .await
}

/// Compute rolling rejection rate for an item over the last `window_days`.
/// Returns (sampled, rejected, rate_pct).
pub async fn item_rejection_rate(
    conn: &mut AsyncPgConnection,
    item_id: i64,
    since: DateTime<Utc>,
) -> QueryResult<(i64, i64, Decimal)> {
    use diesel::sql_types::{BigInt, Numeric, Timestamptz};
    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = BigInt)]
        sampled: i64,
        #[diesel(sql_type = BigInt)]
        rejected: i64,
        #[diesel(sql_type = Numeric)]
        rate: Decimal,
    }
    let r: Row = diesel::sql_query(
        r#"
        SELECT
            COALESCE(SUM(sample_size), 0)::BIGINT AS sampled,
            COALESCE(SUM(rejected_count), 0)::BIGINT AS rejected,
            CASE
                WHEN COALESCE(SUM(sample_size), 0) = 0 THEN 0::NUMERIC
                ELSE ROUND(SUM(rejected_count)::NUMERIC / SUM(sample_size)::NUMERIC * 100, 4)
            END AS rate
        FROM inspections
        WHERE item_id = $1
          AND inspected_at >= $2
        "#,
    )
    .bind::<BigInt, _>(item_id)
    .bind::<Timestamptz, _>(since)
    .get_result(conn)
    .await?;
    Ok((r.sampled, r.rejected, r.rate))
}

pub async fn insert_ncr(
    conn: &mut AsyncPgConnection,
    n: NewNonConformanceReport<'_>,
) -> QueryResult<NonConformanceReport> {
    diesel::insert_into(non_conformance_reports::table)
        .values(&n)
        .returning(NonConformanceReport::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_ncrs(
    conn: &mut AsyncPgConnection,
    item_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<Vec<NonConformanceReport>> {
    let mut q = non_conformance_reports::table.into_boxed();
    if let Some(i) = item_id {
        q = q.filter(non_conformance_reports::item_id.eq(i));
    }
    q.order(non_conformance_reports::created_at.desc())
        .offset(offset)
        .limit(limit)
        .select(NonConformanceReport::as_select())
        .load(conn)
        .await
}
