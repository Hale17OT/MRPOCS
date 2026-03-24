//! Inventory repositories. Movements are recorded via the immutable
//! `inventory_transactions` ledger; balance rows are derived state updated
//! in the same transaction.

use chrono::{DateTime, Utc};
use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use rust_decimal::Decimal;

use crate::models::inventory::*;
use crate::schema::{
    cost_layers, cycle_count_lines, cycle_count_plans, inventory_balances, inventory_lots,
    inventory_serials, inventory_transactions,
};

// --------------------------------------------------------------------------
// Lots / Serials
// --------------------------------------------------------------------------

pub async fn upsert_lot(
    conn: &mut AsyncPgConnection,
    new_lot: NewInventoryLot<'_>,
) -> QueryResult<InventoryLot> {
    let existing = inventory_lots::table
        .filter(inventory_lots::deleted_at.is_null())
        .filter(inventory_lots::item_id.eq(new_lot.item_id))
        .filter(inventory_lots::lot_number.eq(new_lot.lot_number))
        .select(InventoryLot::as_select())
        .first(conn)
        .await
        .optional()?;
    if let Some(l) = existing {
        return Ok(l);
    }
    diesel::insert_into(inventory_lots::table)
        .values(&new_lot)
        .returning(InventoryLot::as_returning())
        .get_result(conn)
        .await
}

pub async fn upsert_serial(
    conn: &mut AsyncPgConnection,
    new_serial: NewInventorySerial<'_>,
) -> QueryResult<InventorySerial> {
    let existing = inventory_serials::table
        .filter(inventory_serials::deleted_at.is_null())
        .filter(inventory_serials::item_id.eq(new_serial.item_id))
        .filter(inventory_serials::serial_number.eq(new_serial.serial_number))
        .select(InventorySerial::as_select())
        .first(conn)
        .await
        .optional()?;
    if let Some(s) = existing {
        return Ok(s);
    }
    diesel::insert_into(inventory_serials::table)
        .values(&new_serial)
        .returning(InventorySerial::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_lots(
    conn: &mut AsyncPgConnection,
    item_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<InventoryLot>, i64)> {
    let mut q = inventory_lots::table.into_boxed();
    let mut cq = inventory_lots::table.into_boxed();
    q = q.filter(inventory_lots::deleted_at.is_null());
    cq = cq.filter(inventory_lots::deleted_at.is_null());
    if let Some(i) = item_id {
        q = q.filter(inventory_lots::item_id.eq(i));
        cq = cq.filter(inventory_lots::item_id.eq(i));
    }
    let rows = q
        .order((inventory_lots::item_id.asc(), inventory_lots::lot_number.asc()))
        .offset(offset)
        .limit(limit)
        .select(InventoryLot::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((rows, total))
}

// --------------------------------------------------------------------------
// Balances
// --------------------------------------------------------------------------

pub async fn find_balance(
    conn: &mut AsyncPgConnection,
    item_id: i64,
    warehouse_id: i64,
    bin_location_id: Option<i64>,
    lot_id: Option<i64>,
    serial_id: Option<i64>,
    status: &str,
) -> QueryResult<Option<InventoryBalance>> {
    let mut q = inventory_balances::table.into_boxed();
    q = q
        .filter(inventory_balances::item_id.eq(item_id))
        .filter(inventory_balances::warehouse_id.eq(warehouse_id))
        .filter(inventory_balances::status.eq(status));
    match bin_location_id {
        Some(b) => q = q.filter(inventory_balances::bin_location_id.eq(b)),
        None => q = q.filter(inventory_balances::bin_location_id.is_null()),
    }
    match lot_id {
        Some(l) => q = q.filter(inventory_balances::lot_id.eq(l)),
        None => q = q.filter(inventory_balances::lot_id.is_null()),
    }
    match serial_id {
        Some(s) => q = q.filter(inventory_balances::serial_id.eq(s)),
        None => q = q.filter(inventory_balances::serial_id.is_null()),
    }
    q.select(InventoryBalance::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn upsert_balance(
    conn: &mut AsyncPgConnection,
    new: NewInventoryBalance<'_>,
) -> QueryResult<InventoryBalance> {
    diesel::insert_into(inventory_balances::table)
        .values(&new)
        .returning(InventoryBalance::as_returning())
        .get_result(conn)
        .await
}

pub async fn apply_balance_delta(
    conn: &mut AsyncPgConnection,
    balance_id: i64,
    delta: Decimal,
    new_avg_unit_cost: Decimal,
    at: DateTime<Utc>,
) -> QueryResult<InventoryBalance> {
    // Use Diesel DSL arithmetic so the `delta` and version increment are
    // bound parameters rather than interpolated into the SQL string.
    diesel::update(inventory_balances::table.filter(inventory_balances::id.eq(balance_id)))
        .set((
            inventory_balances::quantity.eq(inventory_balances::quantity + delta),
            inventory_balances::avg_unit_cost.eq(new_avg_unit_cost),
            inventory_balances::last_movement_at.eq(at),
            inventory_balances::version.eq(inventory_balances::version + 1),
        ))
        .returning(InventoryBalance::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_balances(
    conn: &mut AsyncPgConnection,
    item_id: Option<i64>,
    warehouse_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> QueryResult<(Vec<InventoryBalance>, i64)> {
    let mut q = inventory_balances::table.into_boxed();
    let mut cq = inventory_balances::table.into_boxed();
    if let Some(i) = item_id {
        q = q.filter(inventory_balances::item_id.eq(i));
        cq = cq.filter(inventory_balances::item_id.eq(i));
    }
    if let Some(w) = warehouse_id {
        q = q.filter(inventory_balances::warehouse_id.eq(w));
        cq = cq.filter(inventory_balances::warehouse_id.eq(w));
    }
    let rows = q
        .order((
            inventory_balances::item_id.asc(),
            inventory_balances::warehouse_id.asc(),
        ))
        .offset(offset)
        .limit(limit)
        .select(InventoryBalance::as_select())
        .load(conn)
        .await?;
    let total = cq.select(count_star()).first::<i64>(conn).await?;
    Ok((rows, total))
}

// --------------------------------------------------------------------------
// Transactions ledger
// --------------------------------------------------------------------------

pub async fn insert_transaction(
    conn: &mut AsyncPgConnection,
    tx: NewInventoryTransaction<'_>,
) -> QueryResult<InventoryTransaction> {
    diesel::insert_into(inventory_transactions::table)
        .values(&tx)
        .returning(InventoryTransaction::as_returning())
        .get_result(conn)
        .await
}

// --------------------------------------------------------------------------
// Cost layers
// --------------------------------------------------------------------------

pub async fn insert_cost_layer(
    conn: &mut AsyncPgConnection,
    new: NewCostLayer,
) -> QueryResult<CostLayer> {
    diesel::insert_into(cost_layers::table)
        .values(&new)
        .returning(CostLayer::as_returning())
        .get_result(conn)
        .await
}

/// Return layers with `qty_remaining > 0` for an (item, warehouse) tuple,
/// ordered by `received_at`. The caller picks ascending (FIFO) or descending
/// (LIFO) and consumes until the requested quantity is satisfied.
pub async fn open_cost_layers(
    conn: &mut AsyncPgConnection,
    item_id: i64,
    warehouse_id: i64,
    ascending: bool,
) -> QueryResult<Vec<CostLayer>> {
    let mut q = cost_layers::table
        .filter(cost_layers::item_id.eq(item_id))
        .filter(cost_layers::warehouse_id.eq(warehouse_id))
        .filter(cost_layers::qty_remaining.gt(Decimal::ZERO))
        .into_boxed();
    if ascending {
        q = q.order((cost_layers::received_at.asc(), cost_layers::id.asc()));
    } else {
        q = q.order((cost_layers::received_at.desc(), cost_layers::id.desc()));
    }
    q.select(CostLayer::as_select()).load(conn).await
}

pub async fn consume_layer_remaining(
    conn: &mut AsyncPgConnection,
    layer_id: i64,
    delta: Decimal,
) -> QueryResult<CostLayer> {
    diesel::update(cost_layers::table.filter(cost_layers::id.eq(layer_id)))
        .set(cost_layers::qty_remaining.eq(cost_layers::qty_remaining - delta))
        .returning(CostLayer::as_returning())
        .get_result(conn)
        .await
}

// --------------------------------------------------------------------------
// Cycle counts
// --------------------------------------------------------------------------

pub async fn insert_cycle_count_plan(
    conn: &mut AsyncPgConnection,
    p: NewCycleCountPlan<'_>,
) -> QueryResult<CycleCountPlan> {
    diesel::insert_into(cycle_count_plans::table)
        .values(&p)
        .returning(CycleCountPlan::as_returning())
        .get_result(conn)
        .await
}

pub async fn insert_cycle_count_line(
    conn: &mut AsyncPgConnection,
    l: NewCycleCountLine,
) -> QueryResult<CycleCountLine> {
    diesel::insert_into(cycle_count_lines::table)
        .values(&l)
        .returning(CycleCountLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_cycle_count_lines(
    conn: &mut AsyncPgConnection,
    plan_id: i64,
) -> QueryResult<Vec<CycleCountLine>> {
    cycle_count_lines::table
        .filter(cycle_count_lines::plan_id.eq(plan_id))
        .order(cycle_count_lines::id.asc())
        .select(CycleCountLine::as_select())
        .load(conn)
        .await
}

pub async fn post_cycle_count_line(
    conn: &mut AsyncPgConnection,
    line_id: i64,
    counted_qty: Decimal,
    variance: Decimal,
    counted_by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<CycleCountLine> {
    diesel::update(cycle_count_lines::table.filter(cycle_count_lines::id.eq(line_id)))
        .set((
            cycle_count_lines::counted_qty.eq(counted_qty),
            cycle_count_lines::variance.eq(variance),
            cycle_count_lines::counted_at.eq(at),
            cycle_count_lines::counted_by.eq(counted_by),
            cycle_count_lines::posted_at.eq(at),
        ))
        .returning(CycleCountLine::as_returning())
        .get_result(conn)
        .await
}

pub async fn close_cycle_count_plan(
    conn: &mut AsyncPgConnection,
    plan_id: i64,
    at: DateTime<Utc>,
) -> QueryResult<CycleCountPlan> {
    diesel::update(cycle_count_plans::table.filter(cycle_count_plans::id.eq(plan_id)))
        .set((
            cycle_count_plans::status.eq("Closed"),
            cycle_count_plans::completed_at.eq(at),
        ))
        .returning(CycleCountPlan::as_returning())
        .get_result(conn)
        .await
}
