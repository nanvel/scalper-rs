use super::client::{BinanceClient, Fees};
use super::market_stream::start_market_stream;
use super::open_interest_stream::start_open_interest_stream;
use super::orders_stream::start_orders_stream;
use crate::exchanges::base::exchange::Exchange;
use crate::exchanges::base::pending::PendingTasks;
use crate::models::{
    CandlesState, Interval, Log, LogLevel, NewOrder, OpenInterestState, Order, OrderBookState,
    OrderFlowState, OrderType, SharedCandlesState, SharedState, Symbol,
};
use crate::utils::retry::run_forever;
use std::sync::{Arc, RwLock, mpsc::Sender};
use std::thread;
use std::time::Duration;
use tokio::runtime;
use tokio::sync::oneshot;
use tokio::time::sleep;

pub struct BinanceUSDFuturesExchange {
    name: &'static str,
    symbol: String,
    candles_limit: usize,
    logs_sender: Sender<Log>,
    orders_sender: Sender<Order>,
    shared_candles_state: Option<SharedCandlesState>,
    client: Arc<BinanceClient>,
    stop_tx: Option<oneshot::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
    pending: PendingTasks,
}

impl Exchange for BinanceUSDFuturesExchange {
    fn name(&self) -> &str {
        self.name
    }

    fn start(
        &mut self,
        interval: Interval,
    ) -> Result<(Symbol, SharedState), Box<dyn std::error::Error>> {
        let symbol = self.client.get_symbol_sync()?;
        symbol.validate()?;

        let shared_candles_state =
            Arc::new(RwLock::new(CandlesState::new(self.candles_limit, interval)));
        let shared_order_book_state = Arc::new(RwLock::new(OrderBookState::new()));
        let shared_order_flow_state = Arc::new(RwLock::new(OrderFlowState::new()));
        let shared_open_interest_state = Arc::new(RwLock::new(OpenInterestState::new()));

        self.shared_candles_state = Some(shared_candles_state.clone());

        let symbol_clone = self.symbol.clone();
        let candles_clone = shared_candles_state.clone();
        let order_book_clone = shared_order_book_state.clone();
        let order_flow_clone = shared_order_flow_state.clone();
        let open_interest_clone = shared_open_interest_state.clone();

        let logs_sender_clone = self.logs_sender.clone();
        let orders_sender_clone = self.orders_sender.clone();

        let client_clone = self.client.clone();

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
                            LogLevel::Warning("AUTH".to_string(), Some(5)),
                            format!("Failed to refresh listen key: {}", e),
                            None,
                        ),
                    };
                    logs_sender.send(log).ok();
                }
            }
        };

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let handle = thread::spawn(move || {
            let rt = runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .expect("Failed to build tokio runtime for streams");

            rt.block_on(async move {
                tokio::select! {
                    _ = run_forever("MARKET", &logs_sender_clone, || start_market_stream(
                        &client_clone,
                        &symbol_clone,
                        500,
                        candles_clone.clone(),
                        order_book_clone.clone(),
                        order_flow_clone.clone(),
                    )) => {}

                    _ = run_forever("OI", &logs_sender_clone, || start_open_interest_stream(
                        &client_clone,
                        open_interest_clone.clone(),
                    )) => {}

                    _ = run_forever("ORDERS", &logs_sender_clone, || start_orders_stream(
                        &client_clone,
                        &symbol_clone,
                        &logs_sender_clone,
                        orders_sender_clone.clone(),
                    )) => {}

                    _ = keep_listen_key_alive(&client_clone, &logs_sender_clone) => {}

                    _ = shutdown_rx => {
                        logs_sender_clone.send(Log::new(LogLevel::Info, "Shutting down market stream listener".to_string(), None)).ok();
                    }
                }

                sleep(Duration::from_millis(10)).await;
            });
        });

        self.stop_tx = Some(shutdown_tx);
        self.handle = Some(handle);

        Ok((
            symbol,
            SharedState {
                candles: shared_candles_state,
                order_book: shared_order_book_state,
                open_interest: shared_open_interest_state,
                order_flow: shared_order_flow_state,
            },
        ))
    }

    fn stop(&mut self) {
        if !self.pending.wait(Duration::from_secs(10)) {
            self.logs_sender
                .send(Log::new(
                    LogLevel::Warning("SHUTDOWN".to_string(), None),
                    "Some order requests did not finish".to_string(),
                    None,
                ))
                .ok();
        }
        if let Some(stop_tx) = self.stop_tx.take() {
            let _ = stop_tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.stop_tx = None;
        self.handle = None;
    }

    fn set_interval(&self, interval: Interval) {
        let Some(shared_candles_state) = self.shared_candles_state.clone() else {
            return;
        };
        shared_candles_state.write().unwrap().clear(interval);

        let client = self.client.clone();
        let logs_sender = self.logs_sender.clone();
        let limit = self.candles_limit;
        thread::spawn(
            move || match client.get_candles_sync(interval_str(interval), limit) {
                Ok(candles) => {
                    shared_candles_state
                        .write()
                        .unwrap()
                        .replace_history(interval, candles);
                }
                Err(e) => {
                    logs_sender
                        .send(Log::new(
                            LogLevel::Warning("CANDLES".to_string(), None),
                            format!("Failed to load candles: {}", e),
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
                            LogLevel::Warning("WARN".to_string(), None),
                            format!("Failed to create order: {:?}", e),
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
                            LogLevel::Warning("WARN".to_string(), None),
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
}

impl BinanceUSDFuturesExchange {
    /// Loads candle history before the streams start; errors abort `start()`.
    fn load_history_sync(&self, interval: Interval) -> Result<(), Box<dyn std::error::Error>> {
        let candles = self
            .client
            .get_candles_sync(interval_str(interval), self.candles_limit)?;
        if let Some(shared_candles_state) = self.shared_candles_state.as_ref() {
            let mut buffer = shared_candles_state.write().unwrap();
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
        let client = Arc::new(BinanceClient::new(
            symbol.clone(),
            access_key.clone(),
            secret_key.clone(),
            fees,
        ));

        Self {
            name: "Binance USD Futures",
            symbol,
            candles_limit,
            logs_sender,
            orders_sender,
            shared_candles_state: None,
            client,
            stop_tx: None,
            handle: None,
            pending: PendingTasks::default(),
        }
    }
}

fn interval_str(interval: Interval) -> &'static str {
    match interval {
        Interval::M1 => "1m",
        Interval::M5 => "5m",
        Interval::M15 => "15m",
        Interval::H1 => "1h",
    }
}
