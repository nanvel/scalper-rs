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

/// Cancel every open order, then send the reduce-only flatten order if there is a position.
pub fn exit_position(trader: &Trader, exchange: &dyn Exchange) {
    for o in trader.get_open_orders() {
        exchange.cancel_order(o.clone());
    }
    if let Some(new_order) = trader.flat() {
        exchange.place_order(new_order);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::orders::tests::{dec, order};
    use crate::models::{
        Interval, NewOrder, OrderSide, OrderStatus, OrderType, Orders, SharedState, Symbol,
    };
    use rust_decimal::Decimal;
    use std::sync::Mutex;
    use std::sync::mpsc;

    #[derive(Default)]
    struct RecordingExchange {
        placed: Mutex<Vec<(OrderType, OrderSide, Decimal, bool)>>,
        canceled: Mutex<Vec<String>>,
    }

    impl Exchange for RecordingExchange {
        fn name(&self) -> &str {
            "recording"
        }
        fn start(
            &mut self,
            _: Interval,
        ) -> Result<(Symbol, SharedState), Box<dyn std::error::Error>> {
            Err("not supported".into())
        }
        fn stop(&mut self) {}
        fn set_interval(&self, _: Interval) {}
        fn place_order(&self, o: NewOrder) {
            self.placed.lock().unwrap().push((
                o.order_type,
                o.order_side,
                o.quantity,
                o.reduce_only,
            ));
        }
        fn cancel_order(&self, o: Order) {
            self.canceled.lock().unwrap().push(o.id);
        }
    }

    fn symbol() -> Symbol {
        Symbol {
            slug: "BTCUSDT".to_string(),
            tick_size: dec("0.1"),
            step_size: dec("0.001"),
            min_notional: dec("5"),
        }
    }

    fn trader() -> Trader {
        Trader::new(symbol(), Orders::new(), [1, 2, 3, 4], dec("100"), None)
    }

    fn filled(id: &str, side: OrderSide, qty: &str) -> Order {
        let mut o = order(id, side, OrderStatus::Filled, qty, false);
        o.quantity = dec(qty);
        o
    }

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
        assert_eq!(*ex.canceled.lock().unwrap(), vec!["L1".to_string()]);
        let placed = ex.placed.lock().unwrap();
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
        assert!(ex.placed.lock().unwrap().is_empty());
        assert!(ex.canceled.lock().unwrap().is_empty());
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
