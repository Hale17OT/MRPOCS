//! Phase 8 production models.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::Serialize;
use utoipa::ToSchema;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = production_orders)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct ProductionOrder {
    pub id: i64,
    pub order_number: String,
    pub item_id: i64,
    pub plant_id: i64,
    pub warehouse_id: i64,
    pub quantity: Decimal,
    pub quantity_completed: Decimal,
    pub status: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub required_by: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub start_by: NaiveDate,
    pub planned_order_id: Option<i64>,
    pub bom_id: Option<i64>,
    pub routing_id: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub released_by: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub released_at: Option<DateTime<Utc>>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub completed_at: Option<DateTime<Utc>>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub closed_at: Option<DateTime<Utc>>,
    pub notes: String,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub cancelled_at: Option<DateTime<Utc>>,
    pub cancel_reason: Option<String>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = production_orders)]
pub struct NewProductionOrder<'a> {
    pub order_number: &'a str,
    pub item_id: i64,
    pub plant_id: i64,
    pub warehouse_id: i64,
    pub quantity: Decimal,
    pub status: &'a str,
    pub required_by: NaiveDate,
    pub start_by: NaiveDate,
    pub planned_order_id: Option<i64>,
    pub bom_id: Option<i64>,
    pub routing_id: Option<i64>,
    pub created_by: Option<i64>,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = material_issues)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MaterialIssue {
    pub id: i64,
    pub production_order_id: i64,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub quantity: Decimal,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub issued_at: DateTime<Utc>,
    pub issued_by: Option<i64>,
    pub inventory_tx_id: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = material_issues)]
pub struct NewMaterialIssue {
    pub production_order_id: i64,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub quantity: Decimal,
    pub issued_by: Option<i64>,
    pub inventory_tx_id: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = production_completions)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct ProductionCompletion {
    pub id: i64,
    pub production_order_id: i64,
    pub quantity: Decimal,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub completed_at: DateTime<Utc>,
    pub completed_by: Option<i64>,
    pub inventory_tx_id: Option<i64>,
    pub notes: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = production_completions)]
pub struct NewProductionCompletion<'a> {
    pub production_order_id: i64,
    pub quantity: Decimal,
    pub completed_by: Option<i64>,
    pub inventory_tx_id: Option<i64>,
    pub notes: &'a str,
}
