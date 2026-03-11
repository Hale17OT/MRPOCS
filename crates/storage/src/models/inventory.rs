//! Phase 5 models: lots, serials, balances, ledger, cost layers, cycle counts.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::Serialize;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = inventory_lots)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct InventoryLot {
    pub id: i64,
    pub item_id: i64,
    pub lot_number: String,
    pub vendor_id: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub received_at: DateTime<Utc>,
    #[serde(with = "mrp_common::datetime::date_opt", default)]
    pub expiry_date: Option<NaiveDate>,
    pub notes: String,
    #[serde(skip)]
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = inventory_lots)]
pub struct NewInventoryLot<'a> {
    pub item_id: i64,
    pub lot_number: &'a str,
    pub vendor_id: Option<i64>,
    pub expiry_date: Option<NaiveDate>,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = inventory_serials)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct InventorySerial {
    pub id: i64,
    pub item_id: i64,
    pub serial_number: String,
    pub lot_id: Option<i64>,
    pub status: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub received_at: DateTime<Utc>,
    pub notes: String,
    #[serde(skip)]
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = inventory_serials)]
pub struct NewInventorySerial<'a> {
    pub item_id: i64,
    pub serial_number: &'a str,
    pub lot_id: Option<i64>,
    pub status: &'a str,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = inventory_balances)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct InventoryBalance {
    pub id: i64,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub bin_location_id: Option<i64>,
    pub lot_id: Option<i64>,
    pub serial_id: Option<i64>,
    pub status: String,
    pub quantity: Decimal,
    pub avg_unit_cost: Decimal,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub last_movement_at: DateTime<Utc>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = inventory_balances)]
pub struct NewInventoryBalance<'a> {
    pub item_id: i64,
    pub warehouse_id: i64,
    pub bin_location_id: Option<i64>,
    pub lot_id: Option<i64>,
    pub serial_id: Option<i64>,
    pub status: &'a str,
    pub quantity: Decimal,
    pub avg_unit_cost: Decimal,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = inventory_transactions)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct InventoryTransaction {
    pub id: i64,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub occurred_at: DateTime<Utc>,
    pub movement_kind: String,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub bin_location_id: Option<i64>,
    pub lot_id: Option<i64>,
    pub serial_id: Option<i64>,
    pub status_before: Option<String>,
    pub status_after: String,
    pub quantity: Decimal,
    pub unit_cost: Decimal,
    pub source_doc_type: Option<String>,
    pub source_doc_id: Option<i64>,
    pub performed_by: Option<i64>,
    pub notes: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = inventory_transactions)]
pub struct NewInventoryTransaction<'a> {
    pub movement_kind: &'a str,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub bin_location_id: Option<i64>,
    pub lot_id: Option<i64>,
    pub serial_id: Option<i64>,
    pub status_before: Option<&'a str>,
    pub status_after: &'a str,
    pub quantity: Decimal,
    pub unit_cost: Decimal,
    pub source_doc_type: Option<&'a str>,
    pub source_doc_id: Option<i64>,
    pub performed_by: Option<i64>,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = cost_layers)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct CostLayer {
    pub id: i64,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub layer_seq: i64,
    pub qty_received: Decimal,
    pub qty_remaining: Decimal,
    pub unit_cost: Decimal,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub received_at: DateTime<Utc>,
    pub source_tx_id: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = cost_layers)]
pub struct NewCostLayer {
    pub item_id: i64,
    pub warehouse_id: i64,
    pub qty_received: Decimal,
    pub qty_remaining: Decimal,
    pub unit_cost: Decimal,
    pub source_tx_id: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = cycle_count_plans)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct CycleCountPlan {
    pub id: i64,
    pub warehouse_id: i64,
    pub abc_class: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub scheduled_date: NaiveDate,
    pub status: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = cycle_count_plans)]
pub struct NewCycleCountPlan<'a> {
    pub warehouse_id: i64,
    pub abc_class: &'a str,
    pub scheduled_date: NaiveDate,
    pub status: &'a str,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = cycle_count_lines)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct CycleCountLine {
    pub id: i64,
    pub plan_id: i64,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub expected_qty: Decimal,
    pub counted_qty: Option<Decimal>,
    pub variance: Option<Decimal>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub counted_at: Option<DateTime<Utc>>,
    pub counted_by: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub posted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = cycle_count_lines)]
pub struct NewCycleCountLine {
    pub plan_id: i64,
    pub item_id: i64,
    pub warehouse_id: i64,
    pub expected_qty: Decimal,
}
