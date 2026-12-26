use super::client::{BinanceClient, Fees};
use super::flat::flat_position;
use super::market_stream::start_market_stream;
use super::open_interest_stream::start_open_interest_stream;
use super::orders_stream::start_orders_stream;
use crate::exchanges::base::exchange::Exchange;
use crate::exchanges::base::pending::PendingTasks;
use crate::exchanges::base::runner::StreamRunner;
use crate::exchanges::binance_base::klines::interval_str;
use crate::models::{
    Interval, Log, LogLevel, NewOrder, Order, OrderType, SharedCandlesState, SharedState, Symbol,
};
use crate::utils::retry::run_forever;
use rust_decimal::Decimal;
use std::sync::{Arc, mpsc::Sender};
use std::thread;
use std::time::Duration;
use tokio::time::sleep;

/// Long enough for a flatten whose cancels time out and whose close is slow to answer.
const PENDING_TIMEOUT: Duration = Duration::from_secs(25);

pub struct BinanceUSDFuturesExchange {
    name: &'static str,
    symbol: String,
    candles_limit: usize,
    logs_sender: Sender<Log>,
    orders_sender: Sender<Order>,
    shared_candles_state: Option<SharedCandlesState>,
    client: Arc<BinanceClient>,
    runner: StreamRunner,
    pending: PendingTasks,
}

impl Exchange for BinanceUSDFuturesExchange {
    fn name(&self) -> &str {
        self.name
    }

    fn start(&mut self, interval: Interval) -> anyhow::Result<(Symbol, SharedState)> {
        let symbol = self.client.get_symbol_sync()?;
        symbol.validate().map_err(anyhow::Error::msg)?;

        let shared_state = SharedState::new(self.candles_limit, interval);
        self.shared_candles_state = Some(shared_state.candles.clone());

        self.load_history_sync(interval)?;

        let keep_listen_key_alive = async |client: &BinanceClient, logs_sender: &Sender<Log>| {
            loop {
                sleep(Duration::from_mins(30)).await;
                if client.has_auth() {
                    let log = match client.refresh_listen_key().await {
                        Ok(()) => {
                            Log::new(LogLevel::Info, "Refreshed listen key".to_string(), None)
                        }
                        Err(e) => Log::new(
                            LogLevel::Warning,
                            format!("Failed to refresh listen key: {e}"),
                            None,
                        ),
                    };
                    logs_sender.send(log).ok();
                }
            }
        };

        let symbol_clone = self.symbol.clone();
        let state = shared_state.clone();
        let logs_sender = self.logs_sender.clone();
        let orders_sender = self.orders_sender.clone();
        let client = self.client.clone();
        self.runner.start(self.logs_sender.clone(), async move {
            tokio::select! {
                _ = run_forever("MARKET", &logs_sender, || start_market_stream(
                    &client,
                    &symbol_clone,
                    500,
                    state.candles.clone(),
                    state.order_book.clone(),
                    state.order_flow.clone(),
                )) => {}

                _ = run_forever("OI", &logs_sender, || start_open_interest_stream(
                    &client,
                    state.open_interest.clone(),
                )) => {}

                _ = run_forever("ORDERS", &logs_sender, || start_orders_stream(
                    &client,
                    &symbol_clone,
                    &logs_sender,
                    orders_sender.clone(),
                )) => {}

                _ = keep_listen_key_alive(&client, &logs_sender) => {}
            }
        });

        Ok((symbol, shared_state))
    }

    fn stop(&mut self) {
        if !self.pending.wait(PENDING_TIMEOUT) {
            self.logs_sender
                .send(Log::new(
                    LogLevel::Warning,
                    "Some order requests did not finish".to_string(),
                    None,
                ))
                .ok();
        }
        self.runner.stop();
    }

    fn set_interval(&self, interval: Interval) {
        let Some(shared_candles_state) = self.shared_candles_state.clone() else {
            return;
        };
        shared_candles_state.write().clear(interval);

        let client = self.client.clone();
        let logs_sender = self.logs_sender.clone();
        let limit = self.candles_limit;
        thread::spawn(
            move || match client.get_candles_sync(interval_str(interval), limit) {
                Ok(candles) => {
                    shared_candles_state
                        .write()
                        .replace_history(interval, candles);
                }
                Err(e) => {
                    logs_sender
                        .send(Log::new(
                            LogLevel::Warning,
                            format!("Failed to load candles: {e}"),
                            None,
                        ))
                        .ok();
                }
            },
        );
    }

    fn place_order(&self, new_order: NewOrder) {
        let client = self.client.clone();
        let sender_clone = self.orders_sender.clone();
        let logs_sender_clone = self.logs_sender.clone();
        self.pending.spawn(move || {
            let order = match new_order.order_type {
                OrderType::Stop => client.place_stop_order_sync(new_order),
                _ => client.place_order_sync(new_order),
            };
            match order {
                Ok(order) => {
                    sender_clone.send(order).ok();
                }
                Err(e) => {
                    logs_sender_clone
                        .send(Log::new(
                            LogLevel::Warning,
                            format!("Failed to create order: {e:?}"),
                            None,
                        ))
                        .ok();
                }
            };
        });
    }

    fn cancel_order(&self, order: Order) {
        let client = self.client.clone();
        let orders_sender_clone = self.orders_sender.clone();
        let logs_sender_clone = self.logs_sender.clone();
        self.pending.spawn(move || {
            let result = match order.order_type {
                OrderType::Stop => client.cancel_stop_order_sync(&order),
                _ => client.cancel_order_sync(&order),
            };
            match result {
                Ok(order) => {
                    orders_sender_clone.send(order).ok();
                }
                Err(e) => {
                    logs_sender_clone
                        .send(Log::new(
                            LogLevel::Warning,
                            format!("Failed to cancel order {}: {:?}", order.id, e),
                            None,
                        ))
                        .ok();
                    if let Ok(order) = client.get_order_sync(&order.id) {
                        orders_sender_clone.send(order).ok();
                    }
                }
            }
        });
    }

    fn flat_position(&self, open_orders: Vec<Order>, position: Decimal) {
        let client = self.client.clone();
        let orders_sender = self.orders_sender.clone();
        let logs_sender = self.logs_sender.clone();
        let runtime = self.runner.handle();
        self.pending.spawn(move || {
            runtime.block_on(flat_position(
                client.as_ref(),
                open_orders,
                position,
                &orders_sender,
                &logs_sender,
            ));
        });
    }
}

impl BinanceUSDFuturesExchange {
    /// Loads candle history before the streams start; errors abort `start()`.
    fn load_history_sync(&self, interval: Interval) -> anyhow::Result<()> {
        let candles = self
            .client
            .get_candles_sync(interval_str(interval), self.candles_limit)?;
        if let Some(shared_candles_state) = self.shared_candles_state.as_ref() {
            let mut buffer = shared_candles_state.write();
            buffer.clear(interval);
            for candle in candles {
                buffer.push(candle);
            }
        }
        Ok(())
    }

    pub fn new(
        symbol: String,
        candles_limit: usize,
        orders_sender: Sender<Order>,
        logs_sender: Sender<Log>,
        access_key: Option<String>,
        secret_key: Option<String>,
        fees: Fees,
    ) -> Self {
        let runner = StreamRunner::new();
        let client = Arc::new(BinanceClient::new(
            symbol.clone(),
            access_key.clone(),
            secret_key.clone(),
            fees,
            runner.handle(),
        ));

        Self {
            name: "Binance USD Futures",
            symbol,
            candles_limit,
            logs_sender,
            orders_sender,
            shared_candles_state: None,
            client,
            runner,
            pending: PendingTasks::default(),
        }
    }
}
