//! Finance repos.

use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::models::finance::*;
use crate::schema::{
    ap_invoices, ar_invoices, cost_rollups, gl_accounts, journal_voucher_lines, journal_vouchers,
    variance_records,
};

pub async fn upsert_gl_account(
    conn: &mut AsyncPgConnection,
    a: NewGlAccount<'_>,
) -> QueryResult<GlAccount> {
    // Try insert; if duplicate code, fall through and read the existing row.
    let code = a.code.to_string();
    let inserted = diesel::insert_into(gl_accounts::table)
        .values(&a)
        .on_conflict(gl_accounts::code)
        .do_nothing()
        .returning(GlAccount::as_returning())
        .get_result(conn)
        .await
        .optional()?;
    if let Some(row) = inserted {
        return Ok(row);
    }
    gl_accounts::table
        .filter(gl_accounts::code.eq(code))
        .select(GlAccount::as_select())
        .first(conn)
        .await
}

pub async fn find_account_by_code(
    conn: &mut AsyncPgConnection,
    code: &str,
) -> QueryResult<Option<GlAccount>> {
    gl_accounts::table
        .filter(gl_accounts::code.eq(code))
        .select(GlAccount::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_accounts(conn: &mut AsyncPgConnection) -> QueryResult<Vec<GlAccount>> {
    gl_accounts::table
        .order(gl_accounts::code.asc())
        .select(GlAccount::as_select())
        .load(conn)
        .await
}

pub async fn insert_voucher(
    conn: &mut AsyncPgConnection,
    v: NewJournalVoucher<'_>,
) -> QueryResult<JournalVoucher> {
    diesel::insert_into(journal_vouchers::table)
        .values(&v)
        .returning(JournalVoucher::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_voucher_line(
    conn: &mut AsyncPgConnection,
    l: NewJournalVoucherLine<'_>,
) -> QueryResult<JournalVoucherLine> {
    diesel::insert_into(journal_voucher_lines::table)
        .values(&l)
        .returning(JournalVoucherLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_voucher(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<JournalVoucher>> {
    journal_vouchers::table
        .filter(journal_vouchers::id.eq(id))
        .select(JournalVoucher::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_voucher_lines(
    conn: &mut AsyncPgConnection,
    voucher_id: i64,
) -> QueryResult<Vec<JournalVoucherLine>> {
    journal_voucher_lines::table
        .filter(journal_voucher_lines::voucher_id.eq(voucher_id))
        .order(journal_voucher_lines::line_number.asc())
        .select(JournalVoucherLine::as_select())
        .load(conn)
        .await
}

pub async fn list_vouchers_by_source(
    conn: &mut AsyncPgConnection,
    source_doc_type: &str,
    source_doc_id: i64,
) -> QueryResult<Vec<JournalVoucher>> {
    journal_vouchers::table
        .filter(journal_vouchers::source_doc_type.eq(source_doc_type))
        .filter(journal_vouchers::source_doc_id.eq(source_doc_id))
        .order(journal_vouchers::posted_at.asc())
        .select(JournalVoucher::as_select())
        .load(conn)
        .await
}

pub async fn next_voucher_number(conn: &mut AsyncPgConnection) -> QueryResult<i64> {
    journal_vouchers::table
        .select(count_star())
        .first::<i64>(conn)
        .await
}

pub async fn insert_ap_invoice(
    conn: &mut AsyncPgConnection,
    a: NewApInvoice<'_>,
) -> QueryResult<ApInvoice> {
    diesel::insert_into(ap_invoices::table)
        .values(&a)
        .returning(ApInvoice::as_returning())
        .get_result(conn)
        .await
}

// --------------------------------------------------------------------------
// AR invoices — automation entry points and idempotent lookup helpers.
// --------------------------------------------------------------------------

pub async fn insert_ar_invoice(
    conn: &mut AsyncPgConnection,
    a: NewArInvoice<'_>,
) -> QueryResult<ArInvoice> {
    diesel::insert_into(ar_invoices::table)
        .values(&a)
        .returning(ArInvoice::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_ar_by_source(
    conn: &mut AsyncPgConnection,
    source_doc_type: &str,
    source_doc_id: i64,
) -> QueryResult<Option<ArInvoice>> {
    ar_invoices::table
        .filter(ar_invoices::source_doc_type.eq(source_doc_type))
        .filter(ar_invoices::source_doc_id.eq(source_doc_id))
        .select(ArInvoice::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_ar_invoices(
    conn: &mut AsyncPgConnection,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<ArInvoice>, i64)> {
    let items = ar_invoices::table
        .order(ar_invoices::posted_at.desc())
        .offset(offset)
        .limit(limit)
        .select(ArInvoice::as_select())
        .load(conn)
        .await?;
    let total: i64 = ar_invoices::table
        .select(count_star())
        .first(conn)
        .await?;
    Ok((items, total))
}

pub async fn insert_cost_rollup(
    conn: &mut AsyncPgConnection,
    r: NewCostRollup<'_>,
) -> QueryResult<CostRollup> {
    diesel::insert_into(cost_rollups::table)
        .values(&r)
        .returning(CostRollup::as_returning())
        .get_result(conn)
        .await
}

pub async fn latest_cost_rollup(
    conn: &mut AsyncPgConnection,
    item_id: i64,
) -> QueryResult<Option<CostRollup>> {
    cost_rollups::table
        .filter(cost_rollups::item_id.eq(item_id))
        .order(cost_rollups::rollup_at.desc())
        .limit(1)
        .select(CostRollup::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn insert_variance(
    conn: &mut AsyncPgConnection,
    v: NewVarianceRecord<'_>,
) -> QueryResult<VarianceRecord> {
    diesel::insert_into(variance_records::table)
        .values(&v)
        .returning(VarianceRecord::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_variances_for_order(
    conn: &mut AsyncPgConnection,
    po_id: i64,
) -> QueryResult<Vec<VarianceRecord>> {
    variance_records::table
        .filter(variance_records::production_order_id.eq(po_id))
        .order(variance_records::posted_at.asc())
        .select(VarianceRecord::as_select())
        .load(conn)
        .await
}

