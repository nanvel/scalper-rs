use super::candles::{CandlesState, SharedCandlesState};
use super::interval::Interval;
use super::open_interest::{OpenInterestState, SharedOpenInterestState};
use super::order_book::{OrderBookState, SharedOrderBookState};
use super::order_flow::{OrderFlowState, SharedOrderFlowState};
use parking_lot::RwLock;
use std::sync::Arc;

#[derive(Clone)]
pub struct SharedState {
    pub candles: SharedCandlesState,
    pub order_book: SharedOrderBookState,
    pub open_interest: SharedOpenInterestState,
    pub order_flow: SharedOrderFlowState,
}

impl SharedState {
    /// Empty states; the exchange streams fill them.
    pub fn new(candles_limit: usize, interval: Interval) -> Self {
        Self {
            candles: Arc::new(RwLock::new(CandlesState::new(candles_limit, interval))),
            order_book: Arc::new(RwLock::new(OrderBookState::new())),
            open_interest: Arc::new(RwLock::new(OpenInterestState::new())),
            order_flow: Arc::new(RwLock::new(OrderFlowState::new())),
        }
    }
}
