use crate::exchanges::Exchange;
use crate::models::Order;
use crate::trader::Trader;
use std::sync::mpsc::Receiver;

pub struct Drained {
    pub any: bool,
    pub filled: Vec<Order>,
}

/// Consume every queued order update.
pub fn drain_orders(rx: &Receiver<Order>, trader: &mut Trader) -> Drained {
    let mut drained = Drained {
        any: false,
        filled: Vec::new(),
    };
    while let Ok(order) = rx.try_recv() {
        drained.any = true;
        let id = order.id.clone();
        if trader.consume_order(order)
            && let Some(stored) = trader.get_order(&id)
        {
            drained.filled.push(stored.clone());
        }
    }
    drained
}

/// Cancel every open order, then close the position, if there is anything to do.
pub fn exit_position(trader: &Trader, exchange: &dyn Exchange) {
    let open_orders: Vec<Order> = trader.get_open_orders().into_iter().cloned().collect();
    let position = trader.get_position();
    if !open_orders.is_empty() || !position.is_zero() {
        exchange.exit_position(open_orders, position);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::orders::tests::{dec, order};
    use crate::models::{OrderSide, OrderStatus, OrderType};
    use crate::test_support::{RecordingExchange, filled, trader};
    use std::sync::mpsc;

    #[test]
    fn exit_position_cancels_open_orders_and_flattens_long() {
        let mut t = trader();
        t.consume_order(filled("F1", OrderSide::Buy, "2"));
        t.consume_order(order(
            "L1",
            OrderSide::Buy,
            OrderStatus::Pending,
            "0",
            false,
        ));
        let ex = RecordingExchange::default();
        exit_position(&t, &ex);
        assert_eq!(*ex.canceled.lock(), vec!["L1".to_string()]);
        let placed = ex.placed.lock();
        assert_eq!(placed.len(), 1);
        let (ot, side, qty, ro) = &placed[0];
        assert_eq!(*ot, OrderType::Market);
        assert!(matches!(side, OrderSide::Sell));
        assert_eq!(*qty, dec("2"));
        assert!(*ro);
    }

    #[test]
    fn exit_position_without_position_places_nothing() {
        let t = trader();
        let ex = RecordingExchange::default();
        exit_position(&t, &ex);
        assert!(ex.placed.lock().is_empty());
        assert!(ex.canceled.lock().is_empty());
    }

    #[test]
    fn drain_orders_consumes_all_queued() {
        let mut t = trader();
        let (tx, rx) = mpsc::channel();
        tx.send(filled("1", OrderSide::Buy, "1")).unwrap();
        tx.send(order("2", OrderSide::Buy, OrderStatus::Pending, "0", false))
            .unwrap();
        tx.send(filled("3", OrderSide::Sell, "1")).unwrap();
        let d = drain_orders(&rx, &mut t);
        assert!(d.any);
        assert_eq!(d.filled.len(), 2);
    }
}
