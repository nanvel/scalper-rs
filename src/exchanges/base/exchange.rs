use crate::models::{Interval, NewOrder, Order, SharedState, Symbol};
use rust_decimal::Decimal;

pub trait Exchange: Send + Sync {
    /// Returns the exchange name that is being displayed in the window header.
    fn name(&self) -> &str;

    /// Should return Symbol and SharedState, and then keep them updated.
    /// Use channels to log errors and important events.
    fn start(&mut self, interval: Interval) -> anyhow::Result<(Symbol, SharedState)>;

    /// Gracefully stops all exchange activities and free resources.
    fn stop(&mut self);

    /// Sets `shared_candles_state.interval` and returns immediately.
    /// Clears the buffer synchronously, then loads historical data in the background
    /// (see `CandlesState::replace_history`). Never blocks the UI thread on the network.
    fn set_interval(&self, interval: Interval);

    /// Submits an order.
    /// This method should return immediately, spawn a new thread to submit the order,
    /// then communicate updates or errors using channels.
    fn place_order(&self, new_order: NewOrder);

    /// Cancels an existing order. Similar to `place_order`, this method should return immediately.
    fn cancel_order(&self, order: Order);

    /// Cancels `open_orders`, waits until that is done, then closes the signed `position`
    /// (positive when long) with a reduce-only market order. Returns immediately too.
    fn exit_position(&self, open_orders: Vec<Order>, position: Decimal);
}
