//! Inventory valuation engines (FIFO / LIFO / weighted-average / standard).
//!
//! Each function is pure: it consumes a list of cost layers (or an existing
//! running average) plus a quantity, and returns a [`Consumption`] describing
//! the actual cost charged and a new layer state. The repository layer
//! materialises the consumption against the database.

use rust_decimal::Decimal;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CostingError {
    #[error("insufficient inventory: requested {requested}, available {available}")]
    InsufficientInventory { requested: Decimal, available: Decimal },
    #[error("quantity must be > 0, got {0}")]
    NonPositiveQuantity(Decimal),
    #[error("unit cost cannot be negative, got {0}")]
    NegativeUnitCost(Decimal),
}

/// A snapshot of a cost layer. The IDs are pass-through values that the
/// repository layer uses to persist consumption results — the costing math
/// itself is independent of storage identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerSnapshot<I> {
    pub id: I,
    pub qty_remaining: Decimal,
    pub unit_cost: Decimal,
}

/// Result of consuming `qty` units from a layer queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consumption<I> {
    /// Total cost charged for the consumption. (sum of unit_cost × qty).
    pub total_cost: Decimal,
    /// Weighted-average unit cost of the consumed quantity. Always finite;
    /// useful for posting a single line at one effective unit cost.
    pub effective_unit_cost: Decimal,
    /// Per-layer deltas. Each entry is `(layer.id, qty_taken)` — the
    /// repository decrements `qty_remaining` by that amount.
    pub takes: Vec<(I, Decimal)>,
}

/// FIFO consumption: pass `layers` already sorted oldest-first.
pub fn fifo_consume<I: Clone>(
    layers: &[LayerSnapshot<I>],
    qty: Decimal,
) -> Result<Consumption<I>, CostingError> {
    consume_in_order(layers, qty)
}

/// LIFO consumption: pass `layers` already sorted newest-first.
pub fn lifo_consume<I: Clone>(
    layers: &[LayerSnapshot<I>],
    qty: Decimal,
) -> Result<Consumption<I>, CostingError> {
    consume_in_order(layers, qty)
}

/// Weighted-average update. Given the current `(on_hand_qty, avg_unit_cost)`
/// and a new receipt of `(qty_in, cost_in)`, returns the new pair.
pub fn weighted_average_receive(
    on_hand_qty: Decimal,
    avg_unit_cost: Decimal,
    qty_in: Decimal,
    cost_in: Decimal,
) -> Result<(Decimal, Decimal), CostingError> {
    if qty_in <= Decimal::ZERO {
        return Err(CostingError::NonPositiveQuantity(qty_in));
    }
    if cost_in.is_sign_negative() {
        return Err(CostingError::NegativeUnitCost(cost_in));
    }
    let new_qty = on_hand_qty + qty_in;
    if new_qty == Decimal::ZERO {
        return Ok((Decimal::ZERO, Decimal::ZERO));
    }
    let total_value = (on_hand_qty * avg_unit_cost) + (qty_in * cost_in);
    let new_avg = (total_value / new_qty).round_dp(4);
    Ok((new_qty, new_avg))
}

/// Weighted-average issue: charge `qty_out` at the current average.
pub fn weighted_average_issue(
    on_hand_qty: Decimal,
    avg_unit_cost: Decimal,
    qty_out: Decimal,
) -> Result<(Decimal, Decimal, Decimal), CostingError> {
    if qty_out <= Decimal::ZERO {
        return Err(CostingError::NonPositiveQuantity(qty_out));
    }
    if qty_out > on_hand_qty {
        return Err(CostingError::InsufficientInventory {
            requested: qty_out,
            available: on_hand_qty,
        });
    }
    let charged = (qty_out * avg_unit_cost).round_dp(4);
    let new_qty = on_hand_qty - qty_out;
    Ok((new_qty, avg_unit_cost, charged))
}

/// Standard-cost issue: simply qty × standard_cost.
pub fn standard_cost_issue(qty: Decimal, standard_cost: Decimal) -> Result<Decimal, CostingError> {
    if qty <= Decimal::ZERO {
        return Err(CostingError::NonPositiveQuantity(qty));
    }
    if standard_cost.is_sign_negative() {
        return Err(CostingError::NegativeUnitCost(standard_cost));
    }
    Ok((qty * standard_cost).round_dp(4))
}

fn consume_in_order<I: Clone>(
    layers: &[LayerSnapshot<I>],
    qty: Decimal,
) -> Result<Consumption<I>, CostingError> {
    if qty <= Decimal::ZERO {
        return Err(CostingError::NonPositiveQuantity(qty));
    }
    let available: Decimal = layers.iter().map(|l| l.qty_remaining).sum();
    if qty > available {
        return Err(CostingError::InsufficientInventory { requested: qty, available });
    }
    let mut left = qty;
    let mut total_cost = Decimal::ZERO;
    let mut takes = Vec::new();
    for layer in layers {
        if left == Decimal::ZERO {
            break;
        }
        if layer.qty_remaining == Decimal::ZERO {
            continue;
        }
        let take = if layer.qty_remaining >= left {
            left
        } else {
            layer.qty_remaining
        };
        total_cost += take * layer.unit_cost;
        takes.push((layer.id.clone(), take));
        left -= take;
    }
    let effective_unit_cost = if qty == Decimal::ZERO {
        Decimal::ZERO
    } else {
        (total_cost / qty).round_dp(4)
    };
    Ok(Consumption {
        total_cost: total_cost.round_dp(4),
        effective_unit_cost,
        takes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn layer(id: i64, qty: Decimal, cost: Decimal) -> LayerSnapshot<i64> {
        LayerSnapshot { id, qty_remaining: qty, unit_cost: cost }
    }

    #[test]
    fn fifo_consumes_oldest_first() {
        let layers = vec![
            layer(1, dec!(10), dec!(2.00)),  // oldest
            layer(2, dec!(5), dec!(3.00)),
        ];
        let r = fifo_consume(&layers, dec!(12)).unwrap();
        assert_eq!(r.takes, vec![(1, dec!(10)), (2, dec!(2))]);
        // 10*2 + 2*3 = 26
        assert_eq!(r.total_cost, dec!(26.0000));
        // 26 / 12 = 2.1667
        assert_eq!(r.effective_unit_cost, dec!(2.1667));
    }

    #[test]
    fn lifo_consumes_newest_first() {
        let layers = vec![
            layer(2, dec!(5), dec!(3.00)),   // newest, listed first by caller
            layer(1, dec!(10), dec!(2.00)),
        ];
        let r = lifo_consume(&layers, dec!(7)).unwrap();
        assert_eq!(r.takes, vec![(2, dec!(5)), (1, dec!(2))]);
        assert_eq!(r.total_cost, dec!(19.0000));
    }

    #[test]
    fn insufficient_inventory_is_rejected() {
        let layers = vec![layer(1, dec!(3), dec!(1))];
        let err = fifo_consume(&layers, dec!(10)).unwrap_err();
        assert!(matches!(err, CostingError::InsufficientInventory { .. }));
    }

    #[test]
    fn weighted_average_receive_updates_running_cost() {
        let (new_qty, new_avg) =
            weighted_average_receive(dec!(10), dec!(2.0), dec!(10), dec!(4.0)).unwrap();
        assert_eq!(new_qty, dec!(20));
        // (10*2 + 10*4) / 20 = 3.0000
        assert_eq!(new_avg, dec!(3.0000));
    }

    #[test]
    fn weighted_average_issue_charges_running_cost() {
        let (new_qty, avg, charged) =
            weighted_average_issue(dec!(20), dec!(3.0), dec!(7)).unwrap();
        assert_eq!(new_qty, dec!(13));
        assert_eq!(avg, dec!(3.0));
        assert_eq!(charged, dec!(21.0000));
    }

    #[test]
    fn standard_cost_is_linear() {
        let c = standard_cost_issue(dec!(8), dec!(1.25)).unwrap();
        assert_eq!(c, dec!(10.0000));
    }

    #[test]
    fn rejects_non_positive_qty() {
        let layers = vec![layer(1, dec!(10), dec!(1))];
        assert!(matches!(fifo_consume(&layers, dec!(0)).unwrap_err(), CostingError::NonPositiveQuantity(_)));
        assert!(matches!(fifo_consume(&layers, dec!(-1)).unwrap_err(), CostingError::NonPositiveQuantity(_)));
    }
}
