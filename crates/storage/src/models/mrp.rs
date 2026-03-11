//! Phase 6 models.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::Serialize;
use utoipa::ToSchema;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = mrp_runs)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MrpRun {
    pub id: i64,
    pub plant_id: i64,
    pub horizon_days: i32,
    pub initiated_by: i64,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub initiated_at: DateTime<Utc>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub completed_at: Option<DateTime<Utc>>,
    pub status: String,
    pub sku_count: i32,
    pub exception_count: i32,
    pub planned_order_count: i32,
    pub notes: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = mrp_runs)]
pub struct NewMrpRun<'a> {
    pub plant_id: i64,
    pub horizon_days: i32,
    pub initiated_by: i64,
    pub status: &'a str,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = mrp_demand_inputs)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MrpDemandInput {
    pub id: i64,
    pub run_id: i64,
    pub item_id: i64,
    pub quantity: Decimal,
    #[serde(with = "mrp_common::datetime::date")]
    pub due_date: NaiveDate,
    pub source: String,
    pub parent_demand_id: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = mrp_demand_inputs)]
pub struct NewMrpDemandInput<'a> {
    pub run_id: i64,
    pub item_id: i64,
    pub quantity: Decimal,
    pub due_date: NaiveDate,
    pub source: &'a str,
    pub parent_demand_id: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = mrp_results)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MrpResult {
    pub id: i64,
    pub run_id: i64,
    pub item_id: i64,
    pub gross_requirement: Decimal,
    pub on_hand: Decimal,
    pub safety_stock: Decimal,
    pub net_requirement: Decimal,
    pub planned_qty: Decimal,
    #[serde(with = "mrp_common::datetime::date")]
    pub required_by: NaiveDate,
    pub lot_sizing: String,
    pub explosion_depth: i32,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = mrp_results)]
pub struct NewMrpResult<'a> {
    pub run_id: i64,
    pub item_id: i64,
    pub gross_requirement: Decimal,
    pub on_hand: Decimal,
    pub safety_stock: Decimal,
    pub net_requirement: Decimal,
    pub planned_qty: Decimal,
    pub required_by: NaiveDate,
    pub lot_sizing: &'a str,
    pub explosion_depth: i32,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = mrp_exceptions)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MrpException {
    pub id: i64,
    pub run_id: i64,
    pub item_id: Option<i64>,
    pub classification: String,
    pub detail: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = mrp_exceptions)]
pub struct NewMrpException<'a> {
    pub run_id: i64,
    pub item_id: Option<i64>,
    pub classification: &'a str,
    pub detail: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = planned_production_orders)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct PlannedProductionOrder {
    pub id: i64,
    pub run_id: i64,
    pub item_id: i64,
    pub quantity: Decimal,
    #[serde(with = "mrp_common::datetime::date")]
    pub required_by: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub start_by: NaiveDate,
    pub status: String,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub released_at: Option<DateTime<Utc>>,
    pub released_by: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = planned_production_orders)]
pub struct NewPlannedProductionOrder<'a> {
    pub run_id: i64,
    pub item_id: i64,
    pub quantity: Decimal,
    pub required_by: NaiveDate,
    pub start_by: NaiveDate,
    pub status: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = planned_purchase_requisitions)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct PlannedPurchaseRequisition {
    pub id: i64,
    pub run_id: i64,
    pub item_id: i64,
    pub quantity: Decimal,
    #[serde(with = "mrp_common::datetime::date")]
    pub required_by: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub order_by: NaiveDate,
    pub preferred_vendor_id: Option<i64>,
    pub status: String,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub released_at: Option<DateTime<Utc>>,
    pub released_by: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = planned_purchase_requisitions)]
pub struct NewPlannedPurchaseRequisition<'a> {
    pub run_id: i64,
    pub item_id: i64,
    pub quantity: Decimal,
    pub required_by: NaiveDate,
    pub order_by: NaiveDate,
    pub preferred_vendor_id: Option<i64>,
    pub status: &'a str,
}
