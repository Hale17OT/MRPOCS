//! Phase 4 models: items, vendors, BOM, routing, CSV import batches.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, Deserialize)]
#[diesel(table_name = items)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Item {
    pub id: i64,
    pub sku: String,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub unit_of_measure: String,
    pub valuation_method: String,
    pub standard_cost: Decimal,
    pub lead_time_days: i32,
    pub lot_sizing: String,
    pub fixed_order_qty: Option<Decimal>,
    pub eoq_ordering_cost: Option<Decimal>,
    pub eoq_holding_cost: Option<Decimal>,
    pub safety_stock: Decimal,
    pub abc_class: Option<String>,
    pub lot_tracked: bool,
    pub serial_tracked: bool,
    pub shelf_life_days: Option<i32>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = items)]
pub struct NewItem<'a> {
    pub sku: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub kind: &'a str,
    pub unit_of_measure: &'a str,
    pub valuation_method: &'a str,
    pub standard_cost: Decimal,
    pub lead_time_days: i32,
    pub lot_sizing: &'a str,
    pub fixed_order_qty: Option<Decimal>,
    pub eoq_ordering_cost: Option<Decimal>,
    pub eoq_holding_cost: Option<Decimal>,
    pub safety_stock: Decimal,
    pub abc_class: Option<&'a str>,
    pub lot_tracked: bool,
    pub serial_tracked: bool,
    pub shelf_life_days: Option<i32>,
    pub is_active: bool,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, Deserialize)]
#[diesel(table_name = vendors)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Vendor {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub address_line1: String,
    pub address_line2: String,
    pub city: String,
    pub region: String,
    pub postal_code: String,
    pub country: String,
    pub payment_terms_days: i32,
    pub is_active: bool,
    pub qty_tolerance_pct: Option<Decimal>,
    pub price_tolerance_pct: Option<Decimal>,
    pub recv_tolerance_days: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = vendors)]
pub struct NewVendor<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub contact_email: Option<&'a str>,
    pub contact_phone: Option<&'a str>,
    pub address_line1: &'a str,
    pub address_line2: &'a str,
    pub city: &'a str,
    pub region: &'a str,
    pub postal_code: &'a str,
    pub country: &'a str,
    pub payment_terms_days: i32,
    pub is_active: bool,
    pub qty_tolerance_pct: Option<Decimal>,
    pub price_tolerance_pct: Option<Decimal>,
    pub recv_tolerance_days: Option<i32>,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, Deserialize)]
#[diesel(table_name = vendor_items)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct VendorItem {
    pub id: i64,
    pub vendor_id: i64,
    pub item_id: i64,
    pub vendor_sku: String,
    pub unit_price: Decimal,
    pub lead_time_days: i32,
    pub min_order_qty: Decimal,
    pub currency: String,
    pub is_preferred: bool,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub version: i64,
    /// Envelope-encrypted private negotiated price columns. None until a
    /// finance principal seals one via the protected endpoint. The five
    /// columns are always all-NULL or all-NON-NULL (DB CHECK enforces).
    #[serde(skip)]
    pub negotiated_price_key_version: Option<i32>,
    #[serde(skip)]
    pub negotiated_price_wrap_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub negotiated_price_wrapped_dek: Option<Vec<u8>>,
    #[serde(skip)]
    pub negotiated_price_payload_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub negotiated_price_ciphertext: Option<Vec<u8>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = vendor_items)]
pub struct NewVendorItem<'a> {
    pub vendor_id: i64,
    pub item_id: i64,
    pub vendor_sku: &'a str,
    pub unit_price: Decimal,
    pub lead_time_days: i32,
    pub min_order_qty: Decimal,
    pub currency: &'a str,
    pub is_preferred: bool,
    pub is_active: bool,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = vendor_import_batches)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct VendorImportBatch {
    pub id: i64,
    pub vendor_id: i64,
    pub submitted_by: Option<i64>,
    pub submitted_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub rows_total: i32,
    pub rows_accepted: i32,
    pub rows_rejected: i32,
    pub status: String,
    pub errors: serde_json::Value,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = vendor_import_batches)]
pub struct NewVendorImportBatch<'a> {
    pub vendor_id: i64,
    pub submitted_by: Option<i64>,
    pub rows_total: i32,
    pub rows_accepted: i32,
    pub rows_rejected: i32,
    pub status: &'a str,
    pub errors: serde_json::Value,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = boms)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Bom {
    pub id: i64,
    pub parent_item_id: i64,
    pub version: String,
    pub status: String,
    pub effective_from: NaiveDate,
    pub effective_to: NaiveDate,
    pub description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub approved_by: Option<i64>,
    pub approved_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub record_version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = boms)]
pub struct NewBom<'a> {
    pub parent_item_id: i64,
    pub version: &'a str,
    pub status: &'a str,
    pub effective_from: NaiveDate,
    pub effective_to: NaiveDate,
    pub description: &'a str,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = bom_components)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct BomComponent {
    pub id: i64,
    pub bom_id: i64,
    pub child_item_id: i64,
    pub sequence: i32,
    pub quantity_per: Decimal,
    pub scrap_pct: Decimal,
    pub unit_of_measure: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_from: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_to: NaiveDate,
    pub notes: String,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = bom_components)]
pub struct NewBomComponent<'a> {
    pub bom_id: i64,
    pub child_item_id: i64,
    pub sequence: i32,
    pub quantity_per: Decimal,
    pub scrap_pct: Decimal,
    pub unit_of_measure: &'a str,
    pub effective_from: NaiveDate,
    pub effective_to: NaiveDate,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = routings)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Routing {
    pub id: i64,
    pub item_id: i64,
    pub version: String,
    pub status: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_from: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub effective_to: NaiveDate,
    pub description: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    pub updated_by: Option<i64>,
    pub approved_by: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub approved_at: Option<DateTime<Utc>>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub deleted_at: Option<DateTime<Utc>>,
    pub record_version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = routings)]
pub struct NewRouting<'a> {
    pub item_id: i64,
    pub version: &'a str,
    pub status: &'a str,
    pub effective_from: NaiveDate,
    pub effective_to: NaiveDate,
    pub description: &'a str,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = routing_operations)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct RoutingOperation {
    pub id: i64,
    pub routing_id: i64,
    pub sequence: i32,
    pub work_center_id: i64,
    pub description: String,
    pub setup_minutes: Decimal,
    pub run_minutes_per_unit: Decimal,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = routing_operations)]
pub struct NewRoutingOperation<'a> {
    pub routing_id: i64,
    pub sequence: i32,
    pub work_center_id: i64,
    pub description: &'a str,
    pub setup_minutes: Decimal,
    pub run_minutes_per_unit: Decimal,
}
