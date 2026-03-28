//! Procurement repository helpers.

use chrono::{DateTime, Utc};
use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use rust_decimal::Decimal;

use crate::models::procurement::*;
use crate::schema::{
    goods_receipt_lines, goods_receipts, purchase_order_lines, purchase_orders,
    three_way_match_results, vendor_invoice_lines, vendor_invoices,
};

pub async fn insert_po(
    conn: &mut AsyncPgConnection,
    po: NewPurchaseOrder<'_>,
) -> QueryResult<PurchaseOrder> {
    diesel::insert_into(purchase_orders::table)
        .values(&po)
        .returning(PurchaseOrder::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_po_line(
    conn: &mut AsyncPgConnection,
    l: NewPurchaseOrderLine<'_>,
) -> QueryResult<PurchaseOrderLine> {
    diesel::insert_into(purchase_order_lines::table)
        .values(&l)
        .returning(PurchaseOrderLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_po(conn: &mut AsyncPgConnection, id: i64) -> QueryResult<Option<PurchaseOrder>> {
    purchase_orders::table
        .filter(purchase_orders::id.eq(id))
        .select(PurchaseOrder::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_pos(
    conn: &mut AsyncPgConnection,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<PurchaseOrder>, i64)> {
    let rows = purchase_orders::table
        .order(purchase_orders::id.desc())
        .offset(offset)
        .limit(limit)
        .select(PurchaseOrder::as_select())
        .load(conn)
        .await?;
    let total = purchase_orders::table
        .select(count_star())
        .first(conn)
        .await?;
    Ok((rows, total))
}

pub async fn list_po_lines(
    conn: &mut AsyncPgConnection,
    po_id: i64,
) -> QueryResult<Vec<PurchaseOrderLine>> {
    purchase_order_lines::table
        .filter(purchase_order_lines::purchase_order_id.eq(po_id))
        .order(purchase_order_lines::line_number.asc())
        .select(PurchaseOrderLine::as_select())
        .load(conn)
        .await
}

pub async fn find_po_line(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<PurchaseOrderLine>> {
    purchase_order_lines::table
        .filter(purchase_order_lines::id.eq(id))
        .select(PurchaseOrderLine::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn set_po_status(
    conn: &mut AsyncPgConnection,
    po_id: i64,
    expected: &str,
    new_status: &str,
    approver: Option<i64>,
    approved_at: Option<DateTime<Utc>>,
    at: DateTime<Utc>,
) -> QueryResult<Option<PurchaseOrder>> {
    diesel::update(
        purchase_orders::table
            .filter(purchase_orders::id.eq(po_id))
            .filter(purchase_orders::status.eq(expected)),
    )
    .set((
        purchase_orders::status.eq(new_status.to_string()),
        purchase_orders::approved_by.eq(approver),
        purchase_orders::approved_at.eq(approved_at),
        purchase_orders::updated_at.eq(at),
    ))
    .returning(PurchaseOrder::as_returning())
    .get_result(conn)
    .await
    .optional()
}

pub async fn add_quantity_received(
    conn: &mut AsyncPgConnection,
    po_line_id: i64,
    delta: Decimal,
) -> QueryResult<PurchaseOrderLine> {
    diesel::update(purchase_order_lines::table.filter(purchase_order_lines::id.eq(po_line_id)))
        .set(
            purchase_order_lines::quantity_received
                .eq(purchase_order_lines::quantity_received + delta),
        )
        .returning(PurchaseOrderLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn add_quantity_invoiced(
    conn: &mut AsyncPgConnection,
    po_line_id: i64,
    delta: Decimal,
) -> QueryResult<PurchaseOrderLine> {
    diesel::update(purchase_order_lines::table.filter(purchase_order_lines::id.eq(po_line_id)))
        .set(
            purchase_order_lines::quantity_invoiced
                .eq(purchase_order_lines::quantity_invoiced + delta),
        )
        .returning(PurchaseOrderLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_receipt(
    conn: &mut AsyncPgConnection,
    r: NewGoodsReceipt<'_>,
) -> QueryResult<GoodsReceipt> {
    diesel::insert_into(goods_receipts::table)
        .values(&r)
        .returning(GoodsReceipt::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_receipt_line(
    conn: &mut AsyncPgConnection,
    l: NewGoodsReceiptLine,
) -> QueryResult<GoodsReceiptLine> {
    diesel::insert_into(goods_receipt_lines::table)
        .values(&l)
        .returning(GoodsReceiptLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_receipts(
    conn: &mut AsyncPgConnection,
    po_id: i64,
) -> QueryResult<Vec<GoodsReceipt>> {
    goods_receipts::table
        .filter(goods_receipts::purchase_order_id.eq(po_id))
        .order(goods_receipts::id.asc())
        .select(GoodsReceipt::as_select())
        .load(conn)
        .await
}

pub async fn list_receipt_lines_for_po(
    conn: &mut AsyncPgConnection,
    po_id: i64,
) -> QueryResult<Vec<GoodsReceiptLine>> {
    goods_receipt_lines::table
        .inner_join(goods_receipts::table.on(goods_receipt_lines::receipt_id.eq(goods_receipts::id)))
        .filter(goods_receipts::purchase_order_id.eq(po_id))
        .select(GoodsReceiptLine::as_select())
        .load(conn)
        .await
}

pub async fn insert_invoice(
    conn: &mut AsyncPgConnection,
    inv: NewVendorInvoice<'_>,
) -> QueryResult<VendorInvoice> {
    diesel::insert_into(vendor_invoices::table)
        .values(&inv)
        .returning(VendorInvoice::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_invoice_line(
    conn: &mut AsyncPgConnection,
    l: NewVendorInvoiceLine,
) -> QueryResult<VendorInvoiceLine> {
    diesel::insert_into(vendor_invoice_lines::table)
        .values(&l)
        .returning(VendorInvoiceLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_invoice_lines(
    conn: &mut AsyncPgConnection,
    invoice_id: i64,
) -> QueryResult<Vec<VendorInvoiceLine>> {
    vendor_invoice_lines::table
        .filter(vendor_invoice_lines::invoice_id.eq(invoice_id))
        .order(vendor_invoice_lines::id.asc())
        .select(VendorInvoiceLine::as_select())
        .load(conn)
        .await
}

pub async fn find_invoice(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<VendorInvoice>> {
    vendor_invoices::table
        .filter(vendor_invoices::id.eq(id))
        .select(VendorInvoice::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn set_invoice_status(
    conn: &mut AsyncPgConnection,
    id: i64,
    status: &str,
) -> QueryResult<VendorInvoice> {
    diesel::update(vendor_invoices::table.filter(vendor_invoices::id.eq(id)))
        .set(vendor_invoices::status.eq(status.to_string()))
        .returning(VendorInvoice::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_match(
    conn: &mut AsyncPgConnection,
    r: NewThreeWayMatchResult<'_>,
) -> QueryResult<ThreeWayMatchResult> {
    diesel::insert_into(three_way_match_results::table)
        .values(&r)
        .returning(ThreeWayMatchResult::as_returning())
        .get_result(conn)
        .await
}
