//! Phase 9 finance models.

use chrono::{DateTime, NaiveDate, Utc};
use diesel::prelude::*;
use rust_decimal::Decimal;
use serde::Serialize;
use utoipa::ToSchema;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = gl_accounts)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct GlAccount {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub account_type: String,
    pub normal_balance: String,
    pub is_active: bool,
    pub is_system_managed: bool,
    pub description: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = gl_accounts)]
pub struct NewGlAccount<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub account_type: &'a str,
    pub normal_balance: &'a str,
    pub is_active: bool,
    pub is_system_managed: bool,
    pub description: &'a str,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = journal_vouchers)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct JournalVoucher {
    pub id: i64,
    pub voucher_number: String,
    #[serde(with = "mrp_common::datetime::date")]
    pub voucher_date: NaiveDate,
    pub description: String,
    pub source_doc_type: String,
    pub source_doc_id: i64,
    pub status: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub posted_at: DateTime<Utc>,
    pub posted_by: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub reversed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = journal_vouchers)]
pub struct NewJournalVoucher<'a> {
    pub voucher_number: &'a str,
    pub voucher_date: NaiveDate,
    pub description: &'a str,
    pub source_doc_type: &'a str,
    pub source_doc_id: i64,
    pub status: &'a str,
    pub posted_by: Option<i64>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = journal_voucher_lines)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct JournalVoucherLine {
    pub id: i64,
    pub voucher_id: i64,
    pub line_number: i32,
    pub account_id: i64,
    pub debit: Decimal,
    pub credit: Decimal,
    pub memo: String,
    /// Inline tamper-evidence envelope: AES-256-GCM ciphertext of a
    /// JSON-encoded amount payload sealed under the master KEK. All
    /// five `seal_*` columns are populated atomically on insert; reads
    /// can call `mrp_api::finance::verify_finance_amount` to detect
    /// out-of-band tampering of the plaintext columns. The schema-level
    /// CHECK forbids partial state.
    #[serde(skip)]
    pub seal_key_version: Option<i32>,
    #[serde(skip)]
    pub seal_wrap_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_wrapped_dek: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_payload_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_ciphertext: Option<Vec<u8>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = journal_voucher_lines)]
pub struct NewJournalVoucherLine<'a> {
    pub voucher_id: i64,
    pub line_number: i32,
    pub account_id: i64,
    pub debit: Decimal,
    pub credit: Decimal,
    pub memo: &'a str,
    pub seal_key_version: Option<i32>,
    pub seal_wrap_nonce: Option<&'a [u8]>,
    pub seal_wrapped_dek: Option<&'a [u8]>,
    pub seal_payload_nonce: Option<&'a [u8]>,
    pub seal_ciphertext: Option<&'a [u8]>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = ap_invoices)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct ApInvoice {
    pub id: i64,
    pub invoice_id: i64,
    pub vendor_id: i64,
    pub amount: Decimal,
    #[serde(with = "mrp_common::datetime::date")]
    pub due_date: NaiveDate,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub posted_at: DateTime<Utc>,
    pub voucher_id: Option<i64>,
    pub status: String,
    #[serde(skip)]
    pub seal_key_version: Option<i32>,
    #[serde(skip)]
    pub seal_wrap_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_wrapped_dek: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_payload_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_ciphertext: Option<Vec<u8>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = ap_invoices)]
pub struct NewApInvoice<'a> {
    pub invoice_id: i64,
    pub vendor_id: i64,
    pub amount: Decimal,
    pub due_date: NaiveDate,
    pub voucher_id: Option<i64>,
    pub status: String,
    pub seal_key_version: Option<i32>,
    pub seal_wrap_nonce: Option<&'a [u8]>,
    pub seal_wrapped_dek: Option<&'a [u8]>,
    pub seal_payload_nonce: Option<&'a [u8]>,
    pub seal_ciphertext: Option<&'a [u8]>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = ar_invoices)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct ArInvoice {
    pub id: i64,
    pub customer_label: String,
    pub amount: Decimal,
    #[serde(with = "mrp_common::datetime::date")]
    pub due_date: NaiveDate,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub posted_at: DateTime<Utc>,
    pub voucher_id: Option<i64>,
    pub status: String,
    pub notes: String,
    pub source_doc_type: Option<String>,
    pub source_doc_id: Option<i64>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub cancelled_at: Option<DateTime<Utc>>,
    pub cancel_reason: Option<String>,
    #[serde(skip)]
    pub seal_key_version: Option<i32>,
    #[serde(skip)]
    pub seal_wrap_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_wrapped_dek: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_payload_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_ciphertext: Option<Vec<u8>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = ar_invoices)]
pub struct NewArInvoice<'a> {
    pub customer_label: &'a str,
    pub amount: Decimal,
    pub due_date: NaiveDate,
    pub voucher_id: Option<i64>,
    pub status: &'a str,
    pub notes: &'a str,
    pub source_doc_type: Option<&'a str>,
    pub source_doc_id: Option<i64>,
    pub seal_key_version: Option<i32>,
    pub seal_wrap_nonce: Option<&'a [u8]>,
    pub seal_wrapped_dek: Option<&'a [u8]>,
    pub seal_payload_nonce: Option<&'a [u8]>,
    pub seal_ciphertext: Option<&'a [u8]>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = cost_rollups)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct CostRollup {
    pub id: i64,
    pub item_id: i64,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub rollup_at: DateTime<Utc>,
    pub material_cost: Decimal,
    pub labour_cost: Decimal,
    pub overhead_cost: Decimal,
    pub total_cost: Decimal,
    pub bom_id: Option<i64>,
    pub routing_id: Option<i64>,
    pub detail: serde_json::Value,
    #[serde(skip)]
    pub seal_key_version: Option<i32>,
    #[serde(skip)]
    pub seal_wrap_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_wrapped_dek: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_payload_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_ciphertext: Option<Vec<u8>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = cost_rollups)]
pub struct NewCostRollup<'a> {
    pub item_id: i64,
    pub material_cost: Decimal,
    pub labour_cost: Decimal,
    pub overhead_cost: Decimal,
    pub total_cost: Decimal,
    pub bom_id: Option<i64>,
    pub routing_id: Option<i64>,
    pub detail: serde_json::Value,
    pub seal_key_version: Option<i32>,
    pub seal_wrap_nonce: Option<&'a [u8]>,
    pub seal_wrapped_dek: Option<&'a [u8]>,
    pub seal_payload_nonce: Option<&'a [u8]>,
    pub seal_ciphertext: Option<&'a [u8]>,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = variance_records)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct VarianceRecord {
    pub id: i64,
    pub production_order_id: i64,
    pub variance_kind: String,
    pub standard_amount: Decimal,
    pub actual_amount: Decimal,
    pub variance: Decimal,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub posted_at: DateTime<Utc>,
    pub voucher_id: Option<i64>,
    #[serde(skip)]
    pub seal_key_version: Option<i32>,
    #[serde(skip)]
    pub seal_wrap_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_wrapped_dek: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_payload_nonce: Option<Vec<u8>>,
    #[serde(skip)]
    pub seal_ciphertext: Option<Vec<u8>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = variance_records)]
pub struct NewVarianceRecord<'a> {
    pub production_order_id: i64,
    pub variance_kind: &'a str,
    pub standard_amount: Decimal,
    pub actual_amount: Decimal,
    pub variance: Decimal,
    pub voucher_id: Option<i64>,
    pub seal_key_version: Option<i32>,
    pub seal_wrap_nonce: Option<&'a [u8]>,
    pub seal_wrapped_dek: Option<&'a [u8]>,
    pub seal_payload_nonce: Option<&'a [u8]>,
    pub seal_ciphertext: Option<&'a [u8]>,
}

