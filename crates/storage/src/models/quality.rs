//! Phase 8 quality models: inspection plans, inspections, defects, NCRs.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::Serialize;
use utoipa::ToSchema;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = defect_codes)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct DefectCode {
    pub id: i64,
    pub code: String,
    pub description: String,
    pub severity: String,
    pub is_active: bool,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = defect_codes)]
pub struct NewDefectCode<'a> {
    pub code: &'a str,
    pub description: &'a str,
    pub severity: &'a str,
    pub is_active: bool,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = inspection_plans)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct InspectionPlan {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub item_id: Option<i64>,
    pub inspection_level: String,
    pub aql: Decimal,
    pub is_active: bool,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: DateTime<Utc>,
    pub created_by: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = inspection_plans)]
pub struct NewInspectionPlan<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub item_id: Option<i64>,
    pub inspection_level: &'a str,
    pub aql: Decimal,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = inspections)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Inspection {
    pub id: i64,
    pub plan_id: i64,
    pub item_id: i64,
    pub plant_id: Option<i64>,
    pub lot_id: Option<i64>,
    pub vendor_id: Option<i64>,
    pub production_order_id: Option<i64>,
    pub lot_size: i32,
    pub sample_size: i32,
    pub accept_max: i32,
    pub rejected_count: i32,
    pub disposition: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub inspected_at: DateTime<Utc>,
    pub inspected_by: Option<i64>,
    pub notes: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = inspections)]
pub struct NewInspection<'a> {
    pub plan_id: i64,
    pub item_id: i64,
    pub plant_id: Option<i64>,
    pub lot_id: Option<i64>,
    pub vendor_id: Option<i64>,
    pub production_order_id: Option<i64>,
    pub lot_size: i32,
    pub sample_size: i32,
    pub accept_max: i32,
    pub rejected_count: i32,
    pub disposition: &'a str,
    pub inspected_by: Option<i64>,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = inspection_defects)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct InspectionDefect {
    pub id: i64,
    pub inspection_id: i64,
    pub defect_code_id: i64,
    pub count: i32,
    pub notes: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = inspection_defects)]
pub struct NewInspectionDefect<'a> {
    pub inspection_id: i64,
    pub defect_code_id: i64,
    pub count: i32,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = non_conformance_reports)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NonConformanceReport {
    pub id: i64,
    pub item_id: i64,
    pub plant_id: Option<i64>,
    pub vendor_id: Option<i64>,
    pub production_order_id: Option<i64>,
    #[serde(with = "mrp_common::datetime::date")]
    pub window_start: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub window_end: NaiveDate,
    pub rejection_rate_pct: Decimal,
    pub detail: serde_json::Value,
    pub status: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub closed_at: Option<DateTime<Utc>>,
    pub closed_by: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = non_conformance_reports)]
pub struct NewNonConformanceReport<'a> {
    pub item_id: i64,
    pub plant_id: Option<i64>,
    pub vendor_id: Option<i64>,
    pub production_order_id: Option<i64>,
    pub window_start: NaiveDate,
    pub window_end: NaiveDate,
    pub rejection_rate_pct: Decimal,
    pub detail: serde_json::Value,
    pub status: &'a str,
    pub created_by: Option<i64>,
}
