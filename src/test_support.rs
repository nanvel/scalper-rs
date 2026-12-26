//! Test doubles shared by unit tests across modules.

use crate::exchanges::Exchange;
use crate::models::orders::tests::{dec, order};
use crate::models::{
    Interval, NewOrder, Order, OrderSide, OrderStatus, OrderType, Orders, SharedState, Symbol,
};
use crate::trader::Trader;
use parking_lot::Mutex;
use rust_decimal::Decimal;

/// An exchange that records the orders it is asked to place and cancel.
#[derive(Default)]
pub struct RecordingExchange {
    pub placed: Mutex<Vec<(OrderType, OrderSide, Decimal, bool)>>,
    pub canceled: Mutex<Vec<String>>,
}

impl Exchange for RecordingExchange {
    fn name(&self) -> &str {
        "recording"
    }
    fn start(&mut self, _: Interval) -> anyhow::Result<(Symbol, SharedState)> {
        Err(anyhow::anyhow!("not supported"))
    }
    fn stop(&mut self) {}
    fn set_interval(&self, _: Interval) {}
    fn place_order(&self, o: NewOrder) {
        self.placed
            .lock()
            .push((o.order_type, o.order_side, o.quantity, o.reduce_only));
    }
    fn cancel_order(&self, o: Order) {
        self.canceled.lock().push(o.id);
    }
    fn flat_position(&self, open_orders: Vec<Order>, position: Decimal) {
        for o in open_orders {
            self.cancel_order(o);
        }
        if let Some(o) = NewOrder::close(position) {
            self.place_order(o);
        }
    }
}

pub fn symbol() -> Symbol {
    Symbol {
        slug: "BTCUSDT".to_string(),
        tick_size: dec("0.1"),
        step_size: dec("0.001"),
        min_notional: dec("5"),
    }
}

pub fn trader() -> Trader {
    Trader::new(symbol(), Orders::new(), [1, 2, 3, 4], dec("100"), None)
}

/// A fully filled order of `qty` at 100.
pub fn filled(id: &str, side: OrderSide, qty: &str) -> Order {
    let mut o = order(id, side, OrderStatus::Filled, qty, false);
    o.quantity = dec(qty);
    o
}
