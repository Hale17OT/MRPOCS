//! Phase 13 sales / returns repositories.
//!
//! These functions are intentionally small and synchronous in shape — like
//! the other repos in this crate — so callers can compose them inside an
//! explicit transaction when posting an order with its lines.

use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::{AsyncConnection, AsyncPgConnection, RunQueryDsl};

use crate::models::sales::*;
use crate::schema::{sales_leads, sales_order_lines, sales_orders, sales_returns};

// ---------------------------------------------------------------------------
// Leads
// ---------------------------------------------------------------------------

pub async fn insert_lead(
    conn: &mut AsyncPgConnection,
    l: NewSalesLead<'_>,
) -> QueryResult<SalesLead> {
    diesel::insert_into(sales_leads::table)
        .values(&l)
        .returning(SalesLead::as_returning())
        .get_result(conn)
        .await
}

pub async fn link_lead_to_order(
    conn: &mut AsyncPgConnection,
    lead_id: i64,
    order_id: i64,
) -> QueryResult<usize> {
    diesel::update(sales_leads::table.filter(sales_leads::id.eq(lead_id)))
        .set(sales_leads::converted_order_id.eq(order_id))
        .execute(conn)
        .await
}

pub async fn list_leads(
    conn: &mut AsyncPgConnection,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<SalesLead>, i64)> {
    let rows = sales_leads::table
        .order(sales_leads::captured_at.desc())
        .offset(offset)
        .limit(limit)
        .select(SalesLead::as_select())
        .load(conn)
        .await?;
    let total: i64 = sales_leads::table
        .select(count_star())
        .first(conn)
        .await?;
    Ok((rows, total))
}

// ---------------------------------------------------------------------------
// Orders
// ---------------------------------------------------------------------------

/// Insert a sales order header and all of its lines atomically.
pub async fn insert_order_with_lines(
    conn: &mut AsyncPgConnection,
    order: NewSalesOrder<'_>,
    lines: Vec<NewSalesOrderLine>,
) -> QueryResult<(SalesOrder, Vec<SalesOrderLine>)> {
    conn.transaction::<_, diesel::result::Error, _>(|tx| {
        async move {
            let inserted: SalesOrder = diesel::insert_into(sales_orders::table)
                .values(&order)
                .returning(SalesOrder::as_returning())
                .get_result(tx)
                .await?;

            let mut line_rows: Vec<SalesOrderLine> = Vec::with_capacity(lines.len());
            for mut line in lines {
                line.sales_order_id = inserted.id;
                let inserted_line: SalesOrderLine = diesel::insert_into(sales_order_lines::table)
                    .values(&line)
                    .returning(SalesOrderLine::as_returning())
                    .get_result(tx)
                    .await?;
                line_rows.push(inserted_line);
            }

            // Recompute the order header total from the inserted lines.
            let total: rust_decimal::Decimal =
                line_rows.iter().map(|l| l.line_total).sum();
            let final_order: SalesOrder = diesel::update(
                sales_orders::table.filter(sales_orders::id.eq(inserted.id)),
            )
            .set(sales_orders::total_amount.eq(total))
            .returning(SalesOrder::as_returning())
            .get_result(tx)
            .await?;

            Ok((final_order, line_rows))
        }
        .scope_boxed()
    })
    .await
}

pub async fn find_order(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<SalesOrder>> {
    sales_orders::table
        .filter(sales_orders::id.eq(id))
        .select(SalesOrder::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_orders(
    conn: &mut AsyncPgConnection,
    plant_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<SalesOrder>, i64)> {
    let mut q = sales_orders::table.into_boxed();
    let mut cq = sales_orders::table.into_boxed();
    if let Some(p) = plant_id {
        q = q.filter(sales_orders::plant_id.eq(p));
        cq = cq.filter(sales_orders::plant_id.eq(p));
    }
    let rows = q
        .order(sales_orders::ordered_at.desc())
        .offset(offset)
        .limit(limit)
        .select(SalesOrder::as_select())
        .load(conn)
        .await?;
    let total: i64 = cq.select(count_star()).first(conn).await?;
    Ok((rows, total))
}

// ---------------------------------------------------------------------------
// Returns
// ---------------------------------------------------------------------------

pub async fn insert_return(
    conn: &mut AsyncPgConnection,
    r: NewSalesReturn<'_>,
) -> QueryResult<SalesReturn> {
    diesel::insert_into(sales_returns::table)
        .values(&r)
        .returning(SalesReturn::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_returns(
    conn: &mut AsyncPgConnection,
    plant_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<SalesReturn>, i64)> {
    let mut q = sales_returns::table.into_boxed();
    let mut cq = sales_returns::table.into_boxed();
    if let Some(p) = plant_id {
        q = q.filter(sales_returns::plant_id.eq(p));
        cq = cq.filter(sales_returns::plant_id.eq(p));
    }
    let rows = q
        .order(sales_returns::returned_at.desc())
        .offset(offset)
        .limit(limit)
        .select(SalesReturn::as_select())
        .load(conn)
        .await?;
    let total: i64 = cq.select(count_star()).first(conn).await?;
    Ok((rows, total))
}
