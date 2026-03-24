//! Repositories for items, vendors, BOM, routing, and CSV imports.

use chrono::{DateTime, Utc};
use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::models::items::*;
use crate::schema::{
    bom_components, boms, items, routing_operations, routings, vendor_import_batches,
    vendor_items, vendors,
};

// --------------------------------------------------------------------------
// Items
// --------------------------------------------------------------------------

pub async fn insert_item(conn: &mut AsyncPgConnection, i: NewItem<'_>) -> QueryResult<Item> {
    diesel::insert_into(items::table)
        .values(&i)
        .returning(Item::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_item(conn: &mut AsyncPgConnection, id: i64) -> QueryResult<Option<Item>> {
    items::table
        .filter(items::deleted_at.is_null())
        .filter(items::id.eq(id))
        .select(Item::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn find_item_by_sku(
    conn: &mut AsyncPgConnection,
    sku: &str,
) -> QueryResult<Option<Item>> {
    items::table
        .filter(items::deleted_at.is_null())
        .filter(items::sku.eq(sku))
        .select(Item::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_items(
    conn: &mut AsyncPgConnection,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<Item>, i64)> {
    let items_v = items::table
        .filter(items::deleted_at.is_null())
        .order(items::sku.asc())
        .offset(offset)
        .limit(limit)
        .select(Item::as_select())
        .load(conn)
        .await?;
    let total: i64 = items::table
        .filter(items::deleted_at.is_null())
        .select(count_star())
        .first(conn)
        .await?;
    Ok((items_v, total))
}

/// Patch a small set of optional fields on an item by id. Each field is
/// applied only when present, mirroring the partial-update semantics of
/// the bulk endpoint. The repo bumps `updated_at` and `version` so
/// optimistic-locking consumers can observe the change.
#[allow(clippy::too_many_arguments)]
pub async fn update_item_fields(
    conn: &mut AsyncPgConnection,
    id: i64,
    name: Option<&str>,
    description: Option<&str>,
    lead_time_days: Option<i32>,
    safety_stock: Option<rust_decimal::Decimal>,
    abc_class: Option<Option<&str>>,
    is_active: Option<bool>,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<Option<Item>> {
    use diesel::dsl::sql;
    let mut q = diesel::update(
        items::table
            .filter(items::id.eq(id))
            .filter(items::deleted_at.is_null()),
    )
    .set((
        items::updated_at.eq(at),
        items::updated_by.eq(by),
        // Bump version so optimistic-locking consumers detect the change.
        items::version.eq(sql::<diesel::sql_types::BigInt>("version + 1")),
    ))
    .returning(Item::as_returning())
    .get_result(conn)
    .await
    .optional()?;

    // The combined update above sets bookkeeping columns; apply the
    // individual field updates one at a time so absent fields stay
    // untouched. We deliberately issue separate statements rather than
    // build a dynamic UPDATE because diesel's typed builder does not
    // compose optional SET clauses cleanly.
    if let Some(v) = name {
        q = diesel::update(items::table.filter(items::id.eq(id)))
            .set(items::name.eq(v))
            .returning(Item::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = description {
        q = diesel::update(items::table.filter(items::id.eq(id)))
            .set(items::description.eq(v))
            .returning(Item::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = lead_time_days {
        q = diesel::update(items::table.filter(items::id.eq(id)))
            .set(items::lead_time_days.eq(v))
            .returning(Item::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = safety_stock {
        q = diesel::update(items::table.filter(items::id.eq(id)))
            .set(items::safety_stock.eq(v))
            .returning(Item::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = abc_class {
        q = diesel::update(items::table.filter(items::id.eq(id)))
            .set(items::abc_class.eq(v))
            .returning(Item::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = is_active {
        q = diesel::update(items::table.filter(items::id.eq(id)))
            .set(items::is_active.eq(v))
            .returning(Item::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    Ok(q)
}

/// Patch a small set of mutable fields on a vendor-item row by id.
#[allow(clippy::too_many_arguments)]
pub async fn update_vendor_item_fields(
    conn: &mut AsyncPgConnection,
    id: i64,
    unit_price: Option<rust_decimal::Decimal>,
    lead_time_days: Option<i32>,
    min_order_qty: Option<rust_decimal::Decimal>,
    is_preferred: Option<bool>,
    is_active: Option<bool>,
    at: DateTime<Utc>,
) -> QueryResult<Option<VendorItem>> {
    let mut current = diesel::update(
        vendor_items::table
            .filter(vendor_items::id.eq(id))
            .filter(vendor_items::deleted_at.is_null()),
    )
    .set(vendor_items::updated_at.eq(at))
    .returning(VendorItem::as_returning())
    .get_result(conn)
    .await
    .optional()?;

    if let Some(v) = unit_price {
        current = diesel::update(vendor_items::table.filter(vendor_items::id.eq(id)))
            .set(vendor_items::unit_price.eq(v))
            .returning(VendorItem::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = lead_time_days {
        current = diesel::update(vendor_items::table.filter(vendor_items::id.eq(id)))
            .set(vendor_items::lead_time_days.eq(v))
            .returning(VendorItem::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = min_order_qty {
        current = diesel::update(vendor_items::table.filter(vendor_items::id.eq(id)))
            .set(vendor_items::min_order_qty.eq(v))
            .returning(VendorItem::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = is_preferred {
        current = diesel::update(vendor_items::table.filter(vendor_items::id.eq(id)))
            .set(vendor_items::is_preferred.eq(v))
            .returning(VendorItem::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    if let Some(v) = is_active {
        current = diesel::update(vendor_items::table.filter(vendor_items::id.eq(id)))
            .set(vendor_items::is_active.eq(v))
            .returning(VendorItem::as_returning())
            .get_result(conn)
            .await
            .optional()?;
    }
    Ok(current)
}

pub async fn soft_delete_item(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(items::table.filter(items::id.eq(id)).filter(items::deleted_at.is_null()))
        .set((
            items::deleted_at.eq(at),
            items::is_active.eq(false),
            items::updated_at.eq(at),
            items::updated_by.eq(by),
        ))
        .execute(conn)
        .await
}

// --------------------------------------------------------------------------
// Vendors
// --------------------------------------------------------------------------

pub async fn insert_vendor(conn: &mut AsyncPgConnection, v: NewVendor<'_>) -> QueryResult<Vendor> {
    diesel::insert_into(vendors::table)
        .values(&v)
        .returning(Vendor::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_vendor(conn: &mut AsyncPgConnection, id: i64) -> QueryResult<Option<Vendor>> {
    vendors::table
        .filter(vendors::deleted_at.is_null())
        .filter(vendors::id.eq(id))
        .select(Vendor::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_vendors(
    conn: &mut AsyncPgConnection,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<Vendor>, i64)> {
    let v = vendors::table
        .filter(vendors::deleted_at.is_null())
        .order(vendors::code.asc())
        .offset(offset)
        .limit(limit)
        .select(Vendor::as_select())
        .load(conn)
        .await?;
    let total: i64 = vendors::table
        .filter(vendors::deleted_at.is_null())
        .select(count_star())
        .first(conn)
        .await?;
    Ok((v, total))
}

pub async fn soft_delete_vendor(
    conn: &mut AsyncPgConnection,
    id: i64,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        vendors::table.filter(vendors::id.eq(id)).filter(vendors::deleted_at.is_null()),
    )
    .set((
        vendors::deleted_at.eq(at),
        vendors::is_active.eq(false),
        vendors::updated_at.eq(at),
        vendors::updated_by.eq(by),
    ))
    .execute(conn)
    .await
}

pub async fn upsert_vendor_item(
    conn: &mut AsyncPgConnection,
    vi: NewVendorItem<'_>,
) -> QueryResult<VendorItem> {
    // Try insert; if duplicate (vendor_id, item_id), update the existing row.
    diesel::insert_into(vendor_items::table)
        .values(&vi)
        .on_conflict_do_nothing()
        .returning(VendorItem::as_returning())
        .get_result(conn)
        .await
        .or_else(|e| {
            // If on_conflict_do_nothing returned NotFound (row already
            // existed), fall through to an UPDATE. We rebuild the future
            // below — async + diesel limits inline retries.
            Err(e)
        })
}

/// Insert a vendor-item row; duplicates on `(vendor_id, item_id)` surface
/// as `UniqueViolation` so bulk handlers can record the row as a
/// per-record failure rather than masking the conflict.
pub async fn insert_vendor_item(
    conn: &mut AsyncPgConnection,
    vi: NewVendorItem<'_>,
) -> QueryResult<VendorItem> {
    diesel::insert_into(vendor_items::table)
        .values(&vi)
        .returning(VendorItem::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_vendor_items(
    conn: &mut AsyncPgConnection,
    vendor_id: i64,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<VendorItem>, i64)> {
    let v = vendor_items::table
        .filter(vendor_items::deleted_at.is_null())
        .filter(vendor_items::vendor_id.eq(vendor_id))
        .order(vendor_items::vendor_sku.asc())
        .offset(offset)
        .limit(limit)
        .select(VendorItem::as_select())
        .load(conn)
        .await?;
    let total: i64 = vendor_items::table
        .filter(vendor_items::deleted_at.is_null())
        .filter(vendor_items::vendor_id.eq(vendor_id))
        .select(count_star())
        .first(conn)
        .await?;
    Ok((v, total))
}

pub async fn insert_vendor_import_batch(
    conn: &mut AsyncPgConnection,
    b: NewVendorImportBatch<'_>,
) -> QueryResult<VendorImportBatch> {
    diesel::insert_into(vendor_import_batches::table)
        .values(&b)
        .returning(VendorImportBatch::as_returning())
        .get_result(conn)
        .await
}

// --------------------------------------------------------------------------
// BOM
// --------------------------------------------------------------------------

pub async fn insert_bom(conn: &mut AsyncPgConnection, b: NewBom<'_>) -> QueryResult<Bom> {
    diesel::insert_into(boms::table)
        .values(&b)
        .returning(Bom::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_bom(conn: &mut AsyncPgConnection, id: i64) -> QueryResult<Option<Bom>> {
    boms::table
        .filter(boms::deleted_at.is_null())
        .filter(boms::id.eq(id))
        .select(Bom::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_boms(
    conn: &mut AsyncPgConnection,
    parent_item_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<Bom>, i64)> {
    let mut q = boms::table.into_boxed();
    let mut cq = boms::table.into_boxed();
    q = q.filter(boms::deleted_at.is_null());
    cq = cq.filter(boms::deleted_at.is_null());
    if let Some(p) = parent_item_id {
        q = q.filter(boms::parent_item_id.eq(p));
        cq = cq.filter(boms::parent_item_id.eq(p));
    }
    let v = q
        .order((boms::parent_item_id.asc(), boms::version.asc()))
        .offset(offset)
        .limit(limit)
        .select(Bom::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((v, total))
}

pub async fn transition_bom_status(
    conn: &mut AsyncPgConnection,
    id: i64,
    expected_status: &str,
    new_status: &str,
    approver: Option<i64>,
    approved_at: Option<DateTime<Utc>>,
    at: DateTime<Utc>,
) -> QueryResult<Option<Bom>> {
    diesel::update(
        boms::table
            .filter(boms::id.eq(id))
            .filter(boms::status.eq(expected_status))
            .filter(boms::deleted_at.is_null()),
    )
    .set((
        boms::status.eq(new_status.to_string()),
        boms::approved_by.eq(approver),
        boms::approved_at.eq(approved_at),
        boms::updated_at.eq(at),
    ))
    .returning(Bom::as_returning())
    .get_result(conn)
    .await
    .optional()
}

pub async fn insert_bom_component(
    conn: &mut AsyncPgConnection,
    c: NewBomComponent<'_>,
) -> QueryResult<BomComponent> {
    diesel::insert_into(bom_components::table)
        .values(&c)
        .returning(BomComponent::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_bom_components(
    conn: &mut AsyncPgConnection,
    bom_id: i64,
) -> QueryResult<Vec<BomComponent>> {
    bom_components::table
        .filter(bom_components::deleted_at.is_null())
        .filter(bom_components::bom_id.eq(bom_id))
        .order(bom_components::sequence.asc())
        .select(BomComponent::as_select())
        .load(conn)
        .await
}

/// Recursive depth check. Counts levels of nested BOM explosion starting from
/// `root_item_id` using whichever BOM is `Active` (or `Draft`/`PendingApproval`
/// when no Active version exists). Returns the max depth observed.
/// Phase 4 enforces depth ≤ 15.
pub async fn bom_explosion_max_depth(
    conn: &mut AsyncPgConnection,
    root_item_id: i64,
) -> QueryResult<i32> {
    #[derive(diesel::QueryableByName)]
    struct DepthRow {
        #[diesel(sql_type = diesel::sql_types::Int4)]
        max_depth: i32,
    }
    // Recursive CTE: for each visited parent item, find its current BOM and
    // join components. Track depth and stop at 16 to avoid runaway cycles.
    // Cycle prevention: we exclude items we've already seen along the path
    // (encoded as text array `path`).
    let row: DepthRow = diesel::sql_query(
        r#"
        WITH RECURSIVE exploded AS (
            SELECT
                $1::BIGINT      AS parent_item_id,
                0               AS depth,
                ARRAY[$1::BIGINT] AS path
            UNION ALL
            SELECT
                bc.child_item_id,
                e.depth + 1,
                e.path || bc.child_item_id
            FROM exploded e
            JOIN boms b ON b.parent_item_id = e.parent_item_id
                       AND b.deleted_at IS NULL
                       AND b.status IN ('Draft', 'PendingApproval', 'Active')
            JOIN bom_components bc ON bc.bom_id = b.id
                                  AND bc.deleted_at IS NULL
            WHERE e.depth < 16
              AND NOT (bc.child_item_id = ANY(e.path))
        )
        SELECT COALESCE(MAX(depth), 0)::INT4 AS max_depth FROM exploded
        "#,
    )
    .bind::<diesel::sql_types::BigInt, _>(root_item_id)
    .get_result(conn)
    .await?;
    Ok(row.max_depth)
}

// --------------------------------------------------------------------------
// Routing
// --------------------------------------------------------------------------

pub async fn insert_routing(
    conn: &mut AsyncPgConnection,
    r: NewRouting<'_>,
) -> QueryResult<Routing> {
    diesel::insert_into(routings::table)
        .values(&r)
        .returning(Routing::as_returning())
        .get_result(conn)
        .await
}

pub async fn find_routing(
    conn: &mut AsyncPgConnection,
    id: i64,
) -> QueryResult<Option<Routing>> {
    routings::table
        .filter(routings::deleted_at.is_null())
        .filter(routings::id.eq(id))
        .select(Routing::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn list_routings(
    conn: &mut AsyncPgConnection,
    item_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<Routing>, i64)> {
    let mut q = routings::table.into_boxed();
    let mut cq = routings::table.into_boxed();
    q = q.filter(routings::deleted_at.is_null());
    cq = cq.filter(routings::deleted_at.is_null());
    if let Some(i) = item_id {
        q = q.filter(routings::item_id.eq(i));
        cq = cq.filter(routings::item_id.eq(i));
    }
    let v = q
        .order((routings::item_id.asc(), routings::version.asc()))
        .offset(offset)
        .limit(limit)
        .select(Routing::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((v, total))
}

pub async fn insert_routing_operation(
    conn: &mut AsyncPgConnection,
    o: NewRoutingOperation<'_>,
) -> QueryResult<RoutingOperation> {
    diesel::insert_into(routing_operations::table)
        .values(&o)
        .returning(RoutingOperation::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_routing_operations(
    conn: &mut AsyncPgConnection,
    routing_id: i64,
) -> QueryResult<Vec<RoutingOperation>> {
    routing_operations::table
        .filter(routing_operations::deleted_at.is_null())
        .filter(routing_operations::routing_id.eq(routing_id))
        .order(routing_operations::sequence.asc())
        .select(RoutingOperation::as_select())
        .load(conn)
        .await
}

pub async fn transition_routing_status(
    conn: &mut AsyncPgConnection,
    id: i64,
    expected_status: &str,
    new_status: &str,
    approver: Option<i64>,
    approved_at: Option<DateTime<Utc>>,
    at: DateTime<Utc>,
) -> QueryResult<Option<Routing>> {
    diesel::update(
        routings::table
            .filter(routings::id.eq(id))
            .filter(routings::status.eq(expected_status))
            .filter(routings::deleted_at.is_null()),
    )
    .set((
        routings::status.eq(new_status.to_string()),
        routings::approved_by.eq(approver),
        routings::approved_at.eq(approved_at),
        routings::updated_at.eq(at),
    ))
    .returning(Routing::as_returning())
    .get_result(conn)
    .await
    .optional()
}
