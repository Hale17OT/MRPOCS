//! Phase 7 models: POs, lines, goods receipts, vendor invoices, 3WM results.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::Serialize;
use utoipa::ToSchema;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = purchase_orders)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct PurchaseOrder {
    pub id: i64,
    pub po_number: String,
    pub vendor_id: i64,
    pub plant_id: i64,
    pub status: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub order_date: NaiveDate,
    #[serde(with = "mrp_common::datetime::date")]
    pub required_by: NaiveDate,
    pub currency: String,
    pub notes: String,
    pub total_amount: Decimal,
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
    pub closed_at: Option<DateTime<Utc>>,
    pub record_version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = purchase_orders)]
pub struct NewPurchaseOrder<'a> {
    pub po_number: &'a str,
    pub vendor_id: i64,
    pub plant_id: i64,
    pub status: &'a str,
    pub order_date: NaiveDate,
    pub required_by: NaiveDate,
    pub currency: &'a str,
    pub notes: &'a str,
    pub total_amount: Decimal,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = purchase_order_lines)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct PurchaseOrderLine {
    pub id: i64,
    pub purchase_order_id: i64,
    pub line_number: i32,
    pub item_id: i64,
    pub quantity_ordered: Decimal,
    pub quantity_received: Decimal,
    pub quantity_invoiced: Decimal,
    pub unit_price: Decimal,
    pub line_total: Decimal,
    pub expected_warehouse_id: Option<i64>,
    pub notes: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = purchase_order_lines)]
pub struct NewPurchaseOrderLine<'a> {
    pub purchase_order_id: i64,
    pub line_number: i32,
    pub item_id: i64,
    pub quantity_ordered: Decimal,
    pub unit_price: Decimal,
    pub line_total: Decimal,
    pub expected_warehouse_id: Option<i64>,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = goods_receipts)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct GoodsReceipt {
    pub id: i64,
    pub receipt_number: String,
    pub purchase_order_id: i64,
    pub warehouse_id: i64,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub received_at: DateTime<Utc>,
    pub received_by: Option<i64>,
    pub status: String,
    pub notes: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = goods_receipts)]
pub struct NewGoodsReceipt<'a> {
    pub receipt_number: &'a str,
    pub purchase_order_id: i64,
    pub warehouse_id: i64,
    pub received_by: Option<i64>,
    pub status: &'a str,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = goods_receipt_lines)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct GoodsReceiptLine {
    pub id: i64,
    pub receipt_id: i64,
    pub po_line_id: i64,
    pub quantity: Decimal,
    pub lot_id: Option<i64>,
    pub unit_cost: Decimal,
    pub bin_location_id: Option<i64>,
    pub inventory_tx_id: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = goods_receipt_lines)]
pub struct NewGoodsReceiptLine {
    pub receipt_id: i64,
    pub po_line_id: i64,
    pub quantity: Decimal,
    pub lot_id: Option<i64>,
    pub unit_cost: Decimal,
    pub bin_location_id: Option<i64>,
    pub inventory_tx_id: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = vendor_invoices)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct VendorInvoice {
    pub id: i64,
    pub invoice_number: String,
    pub vendor_id: i64,
    pub purchase_order_id: i64,
    #[serde(with = "mrp_common::datetime::date")]
    pub invoice_date: NaiveDate,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub received_at: DateTime<Utc>,
    pub total_amount: Decimal,
    pub currency: String,
    pub status: String,
    pub notes: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = vendor_invoices)]
pub struct NewVendorInvoice<'a> {
    pub invoice_number: &'a str,
    pub vendor_id: i64,
    pub purchase_order_id: i64,
    pub invoice_date: NaiveDate,
    pub total_amount: Decimal,
    pub currency: &'a str,
    pub status: &'a str,
    pub notes: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = vendor_invoice_lines)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct VendorInvoiceLine {
    pub id: i64,
    pub invoice_id: i64,
    pub po_line_id: i64,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub line_total: Decimal,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = vendor_invoice_lines)]
pub struct NewVendorInvoiceLine {
    pub invoice_id: i64,
    pub po_line_id: i64,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub line_total: Decimal,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = three_way_match_results)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct ThreeWayMatchResult {
    pub id: i64,
    pub invoice_id: i64,
    pub purchase_order_id: i64,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub matched_at: DateTime<Utc>,
    pub outcome: String,
    pub detail: serde_json::Value,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = three_way_match_results)]
pub struct NewThreeWayMatchResult<'a> {
    pub invoice_id: i64,
    pub purchase_order_id: i64,
    pub outcome: &'a str,
    pub detail: serde_json::Value,
}
