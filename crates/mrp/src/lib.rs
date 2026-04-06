//! Material Requirements Planning engine.
//!
//! Inputs are plain data structures (no I/O); the API layer loads them from
//! the database, calls [`run_mrp`], and persists the outputs. This keeps the
//! engine deterministic and easy to unit-test.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use thiserror::Error;

pub const MAX_EXPLOSION_DEPTH: u8 = 15;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MrpError {
    #[error("explosion depth exceeded the {MAX_EXPLOSION_DEPTH}-level limit at item {0}")]
    DepthExceeded(i64),
    #[error("invalid lot-sizing parameters for item {item_id}: {detail}")]
    InvalidLotSizing { item_id: i64, detail: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Produce,
    Purchase,
}

#[derive(Debug, Clone)]
pub struct ItemSnapshot {
    pub item_id: i64,
    pub kind: SourceKind,
    pub lead_time_days: i32,
    pub safety_stock: Decimal,
    pub on_hand: Decimal,
    pub lot_sizing: LotSizing,
    /// Active BOM components for produced items (parent → children).
    pub components: Vec<BomComponentSnapshot>,
    /// True when this is a produced item without an Active BOM. The engine
    /// emits a `BomMissing` exception rather than crashing.
    pub bom_missing: bool,
    /// True when this is a produced item without an Active routing. The
    /// engine emits a `RoutingMissing` exception.
    pub routing_missing: bool,
}

#[derive(Debug, Clone)]
pub struct BomComponentSnapshot {
    pub child_item_id: i64,
    pub quantity_per: Decimal,
    /// Scrap percentage 0..100; inflates dependent demand by scrap/100.
    pub scrap_pct: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LotSizing {
    LotForLot,
    FixedOrderQty(Decimal),
    /// EOQ = sqrt(2DS/H) where D=annual demand, S=ordering cost, H=holding cost.
    EconomicOrderQty {
        annual_demand: Decimal,
        ordering_cost: Decimal,
        holding_cost: Decimal,
    },
}

#[derive(Debug, Clone)]
pub struct DemandInput {
    pub item_id: i64,
    pub quantity: Decimal,
    pub due_date: NaiveDate,
    /// Parent demand for explosion lineage. Top-level demand is `None`.
    pub parent_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExceptionKind {
    PastDue,
    OrderTooSoon,
    OrderTooLate,
    InsufficientLeadTime,
    BomMissing,
    RoutingMissing,
    SafetyStockBreach,
}

impl ExceptionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PastDue => "PastDue",
            Self::OrderTooSoon => "OrderTooSoon",
            Self::OrderTooLate => "OrderTooLate",
            Self::InsufficientLeadTime => "InsufficientLeadTime",
            Self::BomMissing => "BomMissing",
            Self::RoutingMissing => "RoutingMissing",
            Self::SafetyStockBreach => "SafetyStockBreach",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlannedOrder {
    pub item_id: i64,
    pub source: SourceKind,
    pub quantity: Decimal,
    pub required_by: NaiveDate,
    pub start_by: NaiveDate,
    pub explosion_depth: i32,
}

#[derive(Debug, Clone)]
pub struct ItemResult {
    pub item_id: i64,
    pub gross_requirement: Decimal,
    pub on_hand: Decimal,
    pub safety_stock: Decimal,
    pub net_requirement: Decimal,
    pub planned_qty: Decimal,
    pub required_by: NaiveDate,
    pub lot_sizing: String,
    pub explosion_depth: i32,
}

#[derive(Debug, Clone)]
pub struct ExceptionRecord {
    pub item_id: Option<i64>,
    pub kind: ExceptionKind,
    pub detail: String,
}

#[derive(Debug)]
pub struct MrpRunOutput {
    pub planned_orders: Vec<PlannedOrder>,
    pub results: Vec<ItemResult>,
    pub exceptions: Vec<ExceptionRecord>,
    /// Dependent demand emitted during BOM explosion. Callers persist these
    /// into `mrp_demand_inputs` with `parent_demand_id` set.
    pub dependent_demand: Vec<DemandInput>,
}

/// Engine entrypoint. `snapshots` is keyed by item_id.
///
/// `today` is the planning origin date. The engine warns (via `PastDue`)
/// when a top-level demand's due_date is on or before `today`.
pub fn run_mrp(
    today: NaiveDate,
    demands: &[DemandInput],
    snapshots: &std::collections::HashMap<i64, ItemSnapshot>,
) -> Result<MrpRunOutput, MrpError> {
    let mut planned_orders = Vec::new();
    let mut results = Vec::new();
    let mut exceptions = Vec::new();
    let mut dependent_demand = Vec::new();

    // BFS over the demand graph so we can guard depth.
    #[derive(Clone)]
    struct Entry {
        demand: DemandInput,
        depth: u8,
    }
    let mut queue: std::collections::VecDeque<Entry> = demands
        .iter()
        .cloned()
        .map(|d| Entry { demand: d, depth: 0 })
        .collect();

    while let Some(Entry { demand, depth }) = queue.pop_front() {
        if depth > MAX_EXPLOSION_DEPTH {
            return Err(MrpError::DepthExceeded(demand.item_id));
        }
        let snap = match snapshots.get(&demand.item_id) {
            Some(s) => s.clone(),
            None => {
                exceptions.push(ExceptionRecord {
                    item_id: Some(demand.item_id),
                    kind: ExceptionKind::BomMissing,
                    detail: format!("no snapshot for item {}", demand.item_id),
                });
                continue;
            }
        };

        // Net = gross - on_hand + safety_stock (treat safety as additional req).
        let net = demand.quantity + snap.safety_stock - snap.on_hand;
        let net_req = if net < Decimal::ZERO { Decimal::ZERO } else { net };

        if snap.on_hand < snap.safety_stock {
            exceptions.push(ExceptionRecord {
                item_id: Some(snap.item_id),
                kind: ExceptionKind::SafetyStockBreach,
                detail: format!(
                    "on-hand {} below safety stock {}",
                    snap.on_hand, snap.safety_stock
                ),
            });
        }
        if demand.due_date <= today && net_req > Decimal::ZERO {
            exceptions.push(ExceptionRecord {
                item_id: Some(snap.item_id),
                kind: ExceptionKind::PastDue,
                detail: format!("demand due {} is at or before run date", demand.due_date),
            });
        }

        let planned_qty = if net_req > Decimal::ZERO {
            apply_lot_sizing(&snap.lot_sizing, net_req).map_err(|e| MrpError::InvalidLotSizing {
                item_id: snap.item_id,
                detail: e,
            })?
        } else {
            Decimal::ZERO
        };
        let lead_time = chrono::Duration::days(snap.lead_time_days as i64);
        let start_by = demand.due_date - lead_time;
        if start_by < today && planned_qty > Decimal::ZERO {
            exceptions.push(ExceptionRecord {
                item_id: Some(snap.item_id),
                kind: ExceptionKind::InsufficientLeadTime,
                detail: format!(
                    "start_by {start_by} before today {today} (lead time {} days)",
                    snap.lead_time_days
                ),
            });
        }

        results.push(ItemResult {
            item_id: snap.item_id,
            gross_requirement: demand.quantity,
            on_hand: snap.on_hand,
            safety_stock: snap.safety_stock,
            net_requirement: net_req,
            planned_qty,
            required_by: demand.due_date,
            lot_sizing: lot_sizing_label(&snap.lot_sizing).into(),
            explosion_depth: depth as i32,
        });

        if planned_qty > Decimal::ZERO {
            planned_orders.push(PlannedOrder {
                item_id: snap.item_id,
                source: snap.kind,
                quantity: planned_qty,
                required_by: demand.due_date,
                start_by,
                explosion_depth: depth as i32,
            });

            if snap.kind == SourceKind::Produce {
                if snap.bom_missing {
                    exceptions.push(ExceptionRecord {
                        item_id: Some(snap.item_id),
                        kind: ExceptionKind::BomMissing,
                        detail: "no Active BOM available for production planning".into(),
                    });
                }
                if snap.routing_missing {
                    exceptions.push(ExceptionRecord {
                        item_id: Some(snap.item_id),
                        kind: ExceptionKind::RoutingMissing,
                        detail: "no Active routing available for production planning".into(),
                    });
                }
                // Explode BOM: emit dependent demand for each child.
                for c in &snap.components {
                    let scrap_factor = Decimal::ONE + (c.scrap_pct / Decimal::from(100));
                    let child_qty = (planned_qty * c.quantity_per * scrap_factor).round_dp(4);
                    let child_demand = DemandInput {
                        item_id: c.child_item_id,
                        quantity: child_qty,
                        due_date: start_by,
                        parent_index: None,
                    };
                    dependent_demand.push(child_demand.clone());
                    queue.push_back(Entry {
                        demand: child_demand,
                        depth: depth + 1,
                    });
                }
            }
        }
    }

    Ok(MrpRunOutput {
        planned_orders,
        results,
        exceptions,
        dependent_demand,
    })
}

fn apply_lot_sizing(rule: &LotSizing, net_req: Decimal) -> Result<Decimal, String> {
    match rule {
        LotSizing::LotForLot => Ok(net_req),
        LotSizing::FixedOrderQty(qty) => {
            if *qty <= Decimal::ZERO {
                return Err("fixed_order_qty must be > 0".into());
            }
            // Round up to nearest multiple of qty.
            let multiples = ((net_req / *qty).ceil()).max(Decimal::ONE);
            Ok(multiples * *qty)
        }
        LotSizing::EconomicOrderQty {
            annual_demand,
            ordering_cost,
            holding_cost,
        } => {
            if *holding_cost <= Decimal::ZERO {
                return Err("eoq holding_cost must be > 0".into());
            }
            if *annual_demand <= Decimal::ZERO || *ordering_cost < Decimal::ZERO {
                return Err("annual_demand must be > 0 and ordering_cost >= 0".into());
            }
            // EOQ = sqrt(2DS / H). Decimal lacks sqrt; compute via f64.
            let d: f64 = (*annual_demand).try_into().map_err(|e| format!("{e}"))?;
            let s: f64 = (*ordering_cost).try_into().map_err(|e| format!("{e}"))?;
            let h: f64 = (*holding_cost).try_into().map_err(|e| format!("{e}"))?;
            let eoq = ((2.0 * d * s) / h).sqrt();
            let eoq_dec = Decimal::try_from(eoq).map_err(|e| format!("{e}"))?;
            // Order at least net_req — never short. Round up to integer.
            let chosen = if eoq_dec > net_req { eoq_dec } else { net_req };
            Ok(chosen.ceil())
        }
    }
}

fn lot_sizing_label(rule: &LotSizing) -> &'static str {
    match rule {
        LotSizing::LotForLot => "LFL",
        LotSizing::FixedOrderQty(_) => "FOQ",
        LotSizing::EconomicOrderQty { .. } => "EOQ",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use rust_decimal_macros::dec;
    use std::collections::HashMap;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn purchase(item_id: i64, on_hand: Decimal, safety: Decimal, lead: i32) -> ItemSnapshot {
        ItemSnapshot {
            item_id,
            kind: SourceKind::Purchase,
            lead_time_days: lead,
            safety_stock: safety,
            on_hand,
            lot_sizing: LotSizing::LotForLot,
            components: vec![],
            bom_missing: false,
            routing_missing: false,
        }
    }

    #[test]
    fn lfl_nets_against_on_hand_and_safety() {
        let mut snaps = HashMap::new();
        snaps.insert(1, purchase(1, dec!(10), dec!(2), 5));
        let demands = vec![DemandInput {
            item_id: 1,
            quantity: dec!(15),
            due_date: date(2026, 6, 1),
            parent_index: None,
        }];
        let out = run_mrp(date(2026, 5, 1), &demands, &snaps).unwrap();
        // gross 15 + safety 2 - on_hand 10 = net 7
        assert_eq!(out.results[0].net_requirement, dec!(7));
        assert_eq!(out.planned_orders[0].quantity, dec!(7));
    }

    #[test]
    fn foq_rounds_up_to_multiple() {
        let mut snaps = HashMap::new();
        let mut s = purchase(1, dec!(0), dec!(0), 5);
        s.lot_sizing = LotSizing::FixedOrderQty(dec!(50));
        snaps.insert(1, s);
        let demands = vec![DemandInput {
            item_id: 1,
            quantity: dec!(120),
            due_date: date(2026, 6, 1),
            parent_index: None,
        }];
        let out = run_mrp(date(2026, 5, 1), &demands, &snaps).unwrap();
        // 120 → ceil(120/50)=3 → 150
        assert_eq!(out.planned_orders[0].quantity, dec!(150));
    }

    #[test]
    fn bom_explosion_emits_dependent_demand() {
        let mut parent = ItemSnapshot {
            item_id: 1,
            kind: SourceKind::Produce,
            lead_time_days: 3,
            safety_stock: dec!(0),
            on_hand: dec!(0),
            lot_sizing: LotSizing::LotForLot,
            components: vec![BomComponentSnapshot {
                child_item_id: 2,
                quantity_per: dec!(2),
                scrap_pct: dec!(0),
            }],
            bom_missing: false,
            routing_missing: false,
        };
        let child = purchase(2, dec!(0), dec!(0), 7);
        let mut snaps = HashMap::new();
        snaps.insert(1, parent);
        snaps.insert(2, child);
        let demands = vec![DemandInput {
            item_id: 1,
            quantity: dec!(10),
            due_date: date(2026, 6, 1),
            parent_index: None,
        }];
        let out = run_mrp(date(2026, 5, 1), &demands, &snaps).unwrap();
        // 10 parents × 2 per = 20 child demand
        let child_qty = out.results.iter().find(|r| r.item_id == 2).unwrap().planned_qty;
        assert_eq!(child_qty, dec!(20));
    }

    #[test]
    fn past_due_demand_is_flagged() {
        let mut snaps = HashMap::new();
        snaps.insert(1, purchase(1, dec!(0), dec!(0), 5));
        let demands = vec![DemandInput {
            item_id: 1,
            quantity: dec!(5),
            due_date: date(2026, 5, 1), // same as today
            parent_index: None,
        }];
        let out = run_mrp(date(2026, 5, 1), &demands, &snaps).unwrap();
        assert!(out.exceptions.iter().any(|e| e.kind == ExceptionKind::PastDue));
        assert!(out.exceptions.iter().any(|e| e.kind == ExceptionKind::InsufficientLeadTime));
    }

    #[test]
    fn safety_stock_breach_is_flagged() {
        let mut snaps = HashMap::new();
        snaps.insert(1, purchase(1, dec!(3), dec!(10), 5));
        let demands = vec![DemandInput {
            item_id: 1,
            quantity: dec!(5),
            due_date: date(2026, 7, 1),
            parent_index: None,
        }];
        let out = run_mrp(date(2026, 5, 1), &demands, &snaps).unwrap();
        assert!(out.exceptions.iter().any(|e| e.kind == ExceptionKind::SafetyStockBreach));
    }
}
