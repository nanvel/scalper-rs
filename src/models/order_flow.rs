use super::timestamp::Timestamp;
use parking_lot::RwLock;
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct OrderFlowState {
    pub buys: BTreeMap<Decimal, Decimal>,
    pub sells: BTreeMap<Decimal, Decimal>,
    pub updated: Timestamp,
    pub online: bool,
}

impl OrderFlowState {
    pub fn new() -> Self {
        Self {
            buys: BTreeMap::new(),
            sells: BTreeMap::new(),
            updated: Timestamp::now(),
            online: false,
        }
    }

    pub fn buy(&mut self, price: Decimal, quantity: Decimal) {
        self.buys.insert(
            price,
            self.buys.get(&price).unwrap_or(&Decimal::ZERO) + quantity,
        );
    }

    pub fn sell(&mut self, price: Decimal, quantity: Decimal) {
        self.sells.insert(
            price,
            self.sells.get(&price).unwrap_or(&Decimal::ZERO) + quantity,
        );
    }

    pub fn reset(&mut self) {
        self.buys.clear();
        self.sells.clear();
        self.updated = Timestamp::now();
    }
}

pub type SharedOrderFlowState = Arc<RwLock<OrderFlowState>>;
