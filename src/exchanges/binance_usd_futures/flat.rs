//! Flattening the position: cancel open orders, wait for the cancels, then close the position.

use crate::exchanges::binance_base::errors::{BinanceError, Result};
use crate::models::{Log, LogLevel, NewOrder, Order, OrderSide};
use futures_util::future::join_all;
use rust_decimal::Decimal;
use std::sync::mpsc::Sender;
use std::time::Duration;
use tokio::time::{sleep, timeout};

/// A cancel that takes longer than this no longer holds back the close.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(3);
/// Pause before the retry, so Binance can release the canceled orders.
const RETRY_DELAY: Duration = Duration::from_millis(300);
/// "ReduceOnly Order is rejected": it conflicts with open orders on the same side.
const REDUCE_ONLY_REJECT: i32 = -2022;

/// The order requests flattening needs.
pub trait FlatClient {
    /// Cancels the order and returns its final state, also when it was already closed.
    async fn cancel(&self, order: &Order) -> Result<Order>;
    async fn place(&self, order: NewOrder) -> Result<Order>;
}

/// Cancels `open_orders`, waits for that, then closes the signed `position` with a
/// reduce-only market order, retried once if Binance rejects it as conflicting with
/// open orders. A failed or slow cancel is logged and does not prevent the close.
pub async fn flat_position(
    client: &impl FlatClient,
    open_orders: Vec<Order>,
    position: Decimal,
    orders_sender: &Sender<Order>,
    logs_sender: &Sender<Log>,
) {
    let warn = |message: String| {
        logs_sender
            .send(Log::new(LogLevel::Warning, message, None))
            .ok();
    };

    let cancels = open_orders.iter().map(|order| async move {
        let result = timeout(CANCEL_TIMEOUT, client.cancel(order)).await;
        (order, result)
    });
    let mut position = position;
    for (order, result) in join_all(cancels).await {
        match result {
            Ok(Ok(canceled)) => {
                position += late_fill(order, &canceled);
                orders_sender.send(canceled).ok();
            }
            Ok(Err(e)) => warn(format!("Failed to cancel order {}: {e:?}", order.id)),
            Err(_) => warn(format!("Canceling order {} timed out", order.id)),
        }
    }

    let Some(close) = NewOrder::close(position) else {
        return;
    };
    let mut result = client.place(close.clone()).await;
    if let Err(BinanceError::ApiError {
        code: REDUCE_ONLY_REJECT,
        ..
    }) = result
    {
        warn("Close rejected (reduce-only), retrying once".to_string());
        sleep(RETRY_DELAY).await;
        result = client.place(close).await;
    }
    match result {
        Ok(order) => {
            orders_sender.send(order).ok();
        }
        Err(e) => warn(format!("Failed to create order: {e:?}")),
    }
}

/// Signed quantity `order` filled after we last saw it and before it was canceled.
fn late_fill(order: &Order, canceled: &Order) -> Decimal {
    let filled = (canceled.executed_quantity - order.executed_quantity).max(Decimal::ZERO);
    match order.order_side {
        OrderSide::Buy => filled,
        OrderSide::Sell => -filled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::orders::tests::{dec, order};
    use crate::models::{OrderStatus, OrderType};
    use crate::test_support::filled;
    use parking_lot::Mutex;
    use std::sync::mpsc::{Receiver, channel};

    /// Records what happens in order; a cancel takes `cancel_time`.
    struct FakeClient {
        events: Mutex<Vec<String>>,
        cancel_time: Duration,
        cancel_fails: bool,
        /// Executed quantity the canceled orders end up with.
        canceled_executed: &'static str,
        /// Error codes for the next `place` calls; afterwards they succeed.
        place_errors: Mutex<Vec<i32>>,
    }

    impl FakeClient {
        fn new() -> Self {
            Self {
                events: Mutex::default(),
                cancel_time: Duration::from_millis(100),
                cancel_fails: false,
                canceled_executed: "0",
                place_errors: Mutex::default(),
            }
        }
        fn events(&self) -> Vec<String> {
            self.events.lock().clone()
        }
    }

    impl FlatClient for FakeClient {
        async fn cancel(&self, o: &Order) -> Result<Order> {
            sleep(self.cancel_time).await;
            self.events.lock().push(format!("canceled {}", o.id));
            if self.cancel_fails {
                return Err(BinanceError::HttpError("down".to_string()));
            }
            Ok(Order {
                order_status: OrderStatus::Canceled,
                executed_quantity: dec(self.canceled_executed),
                ..o.clone()
            })
        }

        async fn place(&self, o: NewOrder) -> Result<Order> {
            assert!(o.reduce_only);
            assert_eq!(o.order_type, OrderType::Market);
            self.events
                .lock()
                .push(format!("{:?} {}", o.order_side, o.quantity));
            let mut errors = self.place_errors.lock();
            if !errors.is_empty() {
                return Err(BinanceError::ApiError {
                    code: errors.remove(0),
                    msg: "rejected".to_string(),
                });
            }
            Ok(filled("close", o.order_side, &o.quantity.to_string()))
        }
    }

    fn open(id: &str, side: OrderSide, executed: &str) -> Order {
        order(id, side, OrderStatus::Pending, executed, false)
    }

    async fn run(
        client: &FakeClient,
        open_orders: Vec<Order>,
        position: &str,
    ) -> (Receiver<Order>, Vec<Log>) {
        let (orders_tx, orders_rx) = channel();
        let (logs_tx, logs_rx) = channel();
        flat_position(client, open_orders, dec(position), &orders_tx, &logs_tx).await;
        drop(logs_tx);
        (orders_rx, logs_rx.iter().collect())
    }

    #[tokio::test(start_paused = true)]
    async fn closes_only_after_every_cancel_finished() {
        let client = FakeClient::new();
        let orders = vec![
            open("a", OrderSide::Sell, "0"),
            open("b", OrderSide::Buy, "0"),
        ];
        let (orders_rx, logs) = run(&client, orders, "8").await;
        assert_eq!(client.events(), ["canceled a", "canceled b", "Sell 8"]);
        let ids: Vec<String> = orders_rx.try_iter().map(|o| o.id).collect();
        assert_eq!(ids, ["a", "b", "close"]);
        assert!(logs.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn fills_that_beat_the_cancel_change_the_close() {
        let mut client = FakeClient::new();
        client.canceled_executed = "5";
        // 2 of the 5 were already part of the position.
        run(&client, vec![open("a", OrderSide::Sell, "2")], "8").await;
        assert_eq!(client.events(), ["canceled a", "Sell 5"]);

        let mut client = FakeClient::new();
        client.canceled_executed = "8";
        run(&client, vec![open("a", OrderSide::Sell, "0")], "8").await;
        assert_eq!(client.events(), ["canceled a"]);
    }

    #[tokio::test(start_paused = true)]
    async fn short_waits_for_cancels_and_counts_late_buys() {
        let mut client = FakeClient::new();
        client.canceled_executed = "5";
        run(&client, vec![open("a", OrderSide::Buy, "2")], "-8").await;
        assert_eq!(client.events(), ["canceled a", "Buy 5"]);
    }

    #[tokio::test(start_paused = true)]
    async fn retries_once_on_reduce_only_reject() {
        let client = FakeClient::new();
        client.place_errors.lock().push(REDUCE_ONLY_REJECT);
        let (orders_rx, _) = run(&client, vec![], "-8").await;
        assert_eq!(client.events(), ["Buy 8", "Buy 8"]);
        assert_eq!(orders_rx.try_iter().count(), 1);

        let client = FakeClient::new();
        client.place_errors.lock().extend([REDUCE_ONLY_REJECT; 3]);
        let (_, logs) = run(&client, vec![], "8").await;
        assert_eq!(client.events(), ["Sell 8", "Sell 8"]);
        assert!(logs.iter().any(|l| l.message.contains("Failed to create")));
    }

    #[tokio::test(start_paused = true)]
    async fn other_errors_are_not_retried() {
        let client = FakeClient::new();
        client.place_errors.lock().push(-2019);
        let (_, logs) = run(&client, vec![], "8").await;
        assert_eq!(client.events(), ["Sell 8"]);
        assert_eq!(logs.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn failed_or_stuck_cancel_does_not_prevent_the_close() {
        let mut client = FakeClient::new();
        client.cancel_fails = true;
        let (_, logs) = run(&client, vec![open("a", OrderSide::Sell, "0")], "8").await;
        assert_eq!(client.events(), ["canceled a", "Sell 8"]);
        assert_eq!(logs.len(), 1);

        let mut client = FakeClient::new();
        client.cancel_time = Duration::from_secs(60);
        let (_, logs) = run(&client, vec![open("a", OrderSide::Sell, "0")], "8").await;
        assert_eq!(client.events(), ["Sell 8"]);
        assert_eq!(logs.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_position_only_cancels() {
        let client = FakeClient::new();
        run(&client, vec![open("a", OrderSide::Buy, "0")], "0").await;
        assert_eq!(client.events(), ["canceled a"]);
    }
}
