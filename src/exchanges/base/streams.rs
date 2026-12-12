use crate::models::{SharedCandlesState, SharedOrderBookState, SharedOrderFlowState};

/// Marks market data offline, so the UI and the trader stop trusting it until the stream reconnects.
pub fn mark_offline(
    candles: &SharedCandlesState,
    book: &SharedOrderBookState,
    flow: &SharedOrderFlowState,
) {
    if let Ok(mut c) = candles.write() {
        c.online = false;
    }
    if let Ok(mut b) = book.write() {
        b.online = false;
    }
    if let Ok(mut f) = flow.write() {
        f.online = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CandlesState, Interval, OrderBookState, OrderFlowState};
    use std::sync::{Arc, RwLock};

    #[test]
    fn mark_offline_sets_all_states_offline() {
        let candles = Arc::new(RwLock::new(CandlesState::new(10, Interval::M1)));
        let book = Arc::new(RwLock::new(OrderBookState::new()));
        let flow = Arc::new(RwLock::new(OrderFlowState::new()));
        candles.write().unwrap().online = true;
        book.write().unwrap().online = true;
        flow.write().unwrap().online = true;

        mark_offline(&candles, &book, &flow);

        assert!(!candles.read().unwrap().online);
        assert!(!book.read().unwrap().online);
        assert!(!flow.read().unwrap().online);
    }
}
