//! Organisational master-data models: plants, warehouses, bin locations,
//! production lines, work centers, shifts, work-center shift assignments.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, AsChangeset, Serialize, Deserialize)]
#[diesel(table_name = plants)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Plant {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub timezone: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = plants)]
pub struct NewPlant<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub timezone: &'a str,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, AsChangeset, Serialize, Deserialize)]
#[diesel(table_name = warehouses)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Warehouse {
    pub id: i64,
    pub plant_id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = warehouses)]
pub struct NewWarehouse<'a> {
    pub plant_id: i64,
    pub code: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, AsChangeset, Serialize, Deserialize)]
#[diesel(table_name = bin_locations)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct BinLocation {
    pub id: i64,
    pub warehouse_id: i64,
    pub aisle: String,
    pub rack: String,
    pub bin: String,
    pub description: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = bin_locations)]
pub struct NewBinLocation<'a> {
    pub warehouse_id: i64,
    pub aisle: &'a str,
    pub rack: &'a str,
    pub bin: &'a str,
    pub description: &'a str,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, AsChangeset, Serialize, Deserialize)]
#[diesel(table_name = production_lines)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct ProductionLine {
    pub id: i64,
    pub plant_id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = production_lines)]
pub struct NewProductionLine<'a> {
    pub plant_id: i64,
    pub code: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, AsChangeset, Serialize, Deserialize)]
#[diesel(table_name = work_centers)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct WorkCenter {
    pub id: i64,
    pub production_line_id: i64,
    pub code: String,
    pub name: String,
    pub description: String,
    pub labour_rate_per_hour: Decimal,
    pub overhead_rate_per_hour: Decimal,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = work_centers)]
pub struct NewWorkCenter<'a> {
    pub production_line_id: i64,
    pub code: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub labour_rate_per_hour: Decimal,
    pub overhead_rate_per_hour: Decimal,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, AsChangeset, Serialize, Deserialize)]
#[diesel(table_name = shifts)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Shift {
    pub id: i64,
    pub plant_id: i64,
    pub code: String,
    pub name: String,
    pub start_minute: i32,
    pub end_minute: i32,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = shifts)]
pub struct NewShift<'a> {
    pub plant_id: i64,
    pub code: &'a str,
    pub name: &'a str,
    pub start_minute: i32,
    pub end_minute: i32,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable)]
#[diesel(table_name = work_center_shifts)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct WorkCenterShift {
    pub id: i64,
    pub work_center_id: i64,
    pub shift_id: i64,
    pub capacity_factor: Decimal,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub created_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = work_center_shifts)]
pub struct NewWorkCenterShift {
    pub work_center_id: i64,
    pub shift_id: i64,
    pub capacity_factor: Decimal,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
}

