#![no_main]

use chrono::NaiveDate;
use libfuzzer_sys::fuzz_target;
use mrp_engine::{
    run_mrp, BomComponentSnapshot, DemandInput, ItemSnapshot, LotSizing, SourceKind,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use std::collections::HashMap;

const MAX_DEMANDS: usize = 256;
const MAX_SNAPSHOTS: usize = 128;
const MAX_COMPONENTS_PER_ITEM: usize = 64;

#[derive(Deserialize)]
struct FuzzCase {
    today: String,
    demands: Vec<DemandWire>,
    snapshots: Vec<ItemSnapshotWire>,
}

#[derive(Deserialize)]
struct DemandWire {
    item_id: i64,
    quantity: String,
    due_date: String,
    parent_index: Option<usize>,
}

#[derive(Deserialize)]
struct ItemSnapshotWire {
    item_id: i64,
    kind: String,
    lead_time_days: i32,
    safety_stock: String,
    on_hand: String,
    lot_sizing: LotSizingWire,
    components: Vec<BomComponentWire>,
    bom_missing: bool,
    routing_missing: bool,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LotSizingWire {
    LotForLot,
    FixedOrderQty {
        qty: String,
    },
    EconomicOrderQty {
        annual_demand: String,
        ordering_cost: String,
        holding_cost: String,
    },
}

#[derive(Deserialize)]
struct BomComponentWire {
    child_item_id: i64,
    quantity_per: String,
    scrap_pct: String,
}

fuzz_target!(|data: &[u8]| {
    let Ok(case) = serde_json::from_slice::<FuzzCase>(data) else {
        return;
    };

    if case.demands.len() > MAX_DEMANDS || case.snapshots.len() > MAX_SNAPSHOTS {
        return;
    }

    let Ok(today) = NaiveDate::parse_from_str(&case.today, "%Y-%m-%d") else {
        return;
    };

    let Some(demands) = parse_demands(&case.demands) else {
        return;
    };
    let Some(snapshots) = parse_snapshots(&case.snapshots) else {
        return;
    };

    let _ = run_mrp(today, &demands, &snapshots);
});

fn parse_demands(wires: &[DemandWire]) -> Option<Vec<DemandInput>> {
    let mut out = Vec::with_capacity(wires.len());
    for wire in wires {
        out.push(DemandInput {
            item_id: wire.item_id,
            quantity: parse_decimal(&wire.quantity)?,
            due_date: NaiveDate::parse_from_str(&wire.due_date, "%Y-%m-%d").ok()?,
            parent_index: wire.parent_index,
        });
    }
    Some(out)
}

fn parse_snapshots(wires: &[ItemSnapshotWire]) -> Option<HashMap<i64, ItemSnapshot>> {
    let mut out = HashMap::with_capacity(wires.len());
    for wire in wires {
        if wire.components.len() > MAX_COMPONENTS_PER_ITEM {
            return None;
        }

        let kind = match wire.kind.as_str() {
            "produce" => SourceKind::Produce,
            "purchase" => SourceKind::Purchase,
            _ => return None,
        };

        let lot_sizing = match &wire.lot_sizing {
            LotSizingWire::LotForLot => LotSizing::LotForLot,
            LotSizingWire::FixedOrderQty { qty } => {
                LotSizing::FixedOrderQty(parse_decimal(qty)?)
            }
            LotSizingWire::EconomicOrderQty {
                annual_demand,
                ordering_cost,
                holding_cost,
            } => LotSizing::EconomicOrderQty {
                annual_demand: parse_decimal(annual_demand)?,
                ordering_cost: parse_decimal(ordering_cost)?,
                holding_cost: parse_decimal(holding_cost)?,
            },
        };

        let mut components = Vec::with_capacity(wire.components.len());
        for component in &wire.components {
            components.push(BomComponentSnapshot {
                child_item_id: component.child_item_id,
                quantity_per: parse_decimal(&component.quantity_per)?,
                scrap_pct: parse_decimal(&component.scrap_pct)?,
            });
        }

        out.insert(
            wire.item_id,
            ItemSnapshot {
                item_id: wire.item_id,
                kind,
                lead_time_days: wire.lead_time_days,
                safety_stock: parse_decimal(&wire.safety_stock)?,
                on_hand: parse_decimal(&wire.on_hand)?,
                lot_sizing,
                components,
                bom_missing: wire.bom_missing,
                routing_missing: wire.routing_missing,
            },
        );
    }
    Some(out)
}

fn parse_decimal(raw: &str) -> Option<Decimal> {
    Decimal::from_str_exact(raw).ok()
}
