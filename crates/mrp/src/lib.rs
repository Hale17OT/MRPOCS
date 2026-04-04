//! Material Requirements Planning engine.

use chrono::NaiveDate;
use rust_decimal::Decimal;

pub const MAX_EXPLOSION_DEPTH: u8 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Produce,
    Purchase,
}

#[derive(Debug, Clone)]
pub struct DemandInput {
    pub item_id: i64,
    pub quantity: Decimal,
    pub due_date: NaiveDate,
}

#[derive(Debug, Clone)]
pub struct PlannedOrder {
    pub item_id: i64,
    pub quantity: Decimal,
    pub required_by: NaiveDate,
}

pub fn plan_lot_for_lot(demands: &[DemandInput]) -> Vec<PlannedOrder> {
    demands
        .iter()
        .filter(|d| d.quantity > Decimal::ZERO)
        .map(|d| PlannedOrder {
            item_id: d.item_id,
            quantity: d.quantity,
            required_by: d.due_date,
        })
        .collect()
}
