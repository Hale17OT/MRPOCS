//! Phase 13 commerce-side models: sales leads, sales orders, sales order
//! lines, and sales returns. These tables back the `sales_conversion`,
//! `return_rate`, and `gmv` reports.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::schema::*;

// ---------------------------------------------------------------------------
// Sales leads
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = sales_leads)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct SalesLead {
    pub id: i64,
    pub plant_id: i64,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub captured_at: DateTime<Utc>,
    pub source: String,
    pub customer_label: String,
    pub converted_order_id: Option<i64>,
    pub created_by: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = sales_leads)]
pub struct NewSalesLead<'a> {
    pub plant_id: i64,
    pub captured_at: DateTime<Utc>,
    pub source: &'a str,
    pub customer_label: &'a str,
    pub converted_order_id: Option<i64>,
    pub created_by: Option<i64>,
}

// ---------------------------------------------------------------------------
// Sales orders
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = sales_orders)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct SalesOrder {
    pub id: i64,
    pub order_number: String,
    pub plant_id: i64,
    pub customer_label: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub ordered_at: DateTime<Utc>,
    pub currency: String,
    pub total_amount: Decimal,
    pub status: String,
    pub lead_id: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: DateTime<Utc>,
    pub created_by: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub cancelled_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = sales_orders)]
pub struct NewSalesOrder<'a> {
    pub order_number: &'a str,
    pub plant_id: i64,
    pub customer_label: &'a str,
    pub ordered_at: DateTime<Utc>,
    pub currency: &'a str,
    pub total_amount: Decimal,
    pub status: &'a str,
    pub lead_id: Option<i64>,
    pub created_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = sales_order_lines)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct SalesOrderLine {
    pub id: i64,
    pub sales_order_id: i64,
    pub line_number: i32,
    pub item_id: i64,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub line_total: Decimal,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = sales_order_lines)]
pub struct NewSalesOrderLine {
    pub sales_order_id: i64,
    pub line_number: i32,
    pub item_id: i64,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub line_total: Decimal,
}

// ---------------------------------------------------------------------------
// Sales returns
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = sales_returns)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct SalesReturn {
    pub id: i64,
    pub rma_number: String,
    pub sales_order_id: i64,
    pub plant_id: i64,
    pub item_id: i64,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub returned_at: DateTime<Utc>,
    pub quantity: Decimal,
    pub refund_amount: Decimal,
    pub reason_code: String,
    pub status: String,
    pub created_by: Option<i64>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = sales_returns)]
pub struct NewSalesReturn<'a> {
    pub rma_number: &'a str,
    pub sales_order_id: i64,
    pub plant_id: i64,
    pub item_id: i64,
    pub returned_at: DateTime<Utc>,
    pub quantity: Decimal,
    pub refund_amount: Decimal,
    pub reason_code: &'a str,
    pub status: &'a str,
    pub created_by: Option<i64>,
}

// ---------------------------------------------------------------------------
// API request / view payloads (used by the sales handlers).
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateSalesLeadRequest {
    pub plant_id: i64,
    pub source: String,
    pub customer_label: Option<String>,
    /// Optional ISO-8601 timestamp; defaults to NOW().
    pub captured_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateSalesOrderRequest {
    pub order_number: String,
    pub plant_id: i64,
    pub customer_label: Option<String>,
    pub lead_id: Option<i64>,
    pub ordered_at: Option<DateTime<Utc>>,
    pub lines: Vec<CreateSalesOrderLineRequest>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateSalesOrderLineRequest {
    pub item_id: i64,
    pub quantity: Decimal,
    pub unit_price: Decimal,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateSalesReturnRequest {
    pub rma_number: String,
    pub sales_order_id: i64,
    pub plant_id: i64,
    pub item_id: i64,
    pub quantity: Decimal,
    pub refund_amount: Decimal,
    pub reason_code: Option<String>,
    pub returned_at: Option<DateTime<Utc>>,
}
