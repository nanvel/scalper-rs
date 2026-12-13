use crate::models::{SharedCandlesState, SharedOrderBookState, SharedOrderFlowState};

/// Marks market data offline, so the UI and the trader stop trusting it until the stream reconnects.
pub fn mark_offline(
    candles: &SharedCandlesState,
    book: &SharedOrderBookState,
    flow: &SharedOrderFlowState,
) {
    candles.write().online = false;
    book.write().online = false;
    flow.write().online = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CandlesState, Interval, OrderBookState, OrderFlowState};
    use parking_lot::RwLock;
    use std::sync::Arc;

    #[test]
    fn mark_offline_sets_all_states_offline() {
        let candles = Arc::new(RwLock::new(CandlesState::new(10, Interval::M1)));
        let book = Arc::new(RwLock::new(OrderBookState::new()));
        let flow = Arc::new(RwLock::new(OrderFlowState::new()));
        candles.write().online = true;
        book.write().online = true;
        flow.write().online = true;

        mark_offline(&candles, &book, &flow);

        assert!(!candles.read().online);
        assert!(!book.read().online);
        assert!(!flow.read().online);
    }

    #[test]
    fn panic_while_holding_a_lock_does_not_poison_it() {
        let candles = Arc::new(RwLock::new(CandlesState::new(10, Interval::M1)));
        let book = Arc::new(RwLock::new(OrderBookState::new()));
        let flow = Arc::new(RwLock::new(OrderFlowState::new()));
        book.write().online = true;

        let held = book.clone();
        let result = std::thread::spawn(move || {
            let _guard = held.write();
            panic!("stream task panicked mid-update");
        })
        .join();
        assert!(result.is_err());

        mark_offline(&candles, &book, &flow);
        assert!(!book.read().online);
    }
}
