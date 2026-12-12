use super::client::BinanceClient;
use super::venue::SpotVenue;
use super::market_stream::start_market_stream;
use crate::exchanges::base::exchange::Exchange;
use crate::utils::retry::run_forever;
use crate::models::{
    CandlesState, Interval, Log, LogLevel, NewOrder, OpenInterestState, Order, OrderBookState,
    OrderFlowState, SharedCandlesState, SharedState, Symbol,
};
use std::sync::{Arc, RwLock, mpsc::Sender};
use std::thread;
use std::time::Duration;
use tokio::runtime;
use tokio::sync::oneshot;
use tokio::time::sleep;

pub struct BinanceSpotExchange {
    name: &'static str,
    symbol: String,
    candles_limit: usize,
    logs_sender: Sender<Log>,
    orders_sender: Sender<Order>,
    shared_candles_state: Option<SharedCandlesState>,
    client: Arc<BinanceClient>,
    stop_tx: Option<oneshot::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Exchange for BinanceSpotExchange {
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

        let logs_sender_clone = self.logs_sender.clone();

        let client_clone = self.client.clone();

        self.load_history_sync(interval)?;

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

                    _ = shutdown_rx => {
                        logs_sender_clone.send(
                            Log::new(
                                LogLevel::Info,
                                "Shutting down market stream listener".to_string(),
                                None,
                            )).ok();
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

    fn stop(&mut self) -> () {
        if let Some(stop_tx) = self.stop_tx.take() {
            let _ = stop_tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.stop_tx = None;
        self.handle = None;
    }

    fn set_interval(&self, interval: Interval) -> () {
        let Some(shared_candles_state) = self.shared_candles_state.clone() else {
            return;
        };
        shared_candles_state.write().unwrap().clear(interval);

        let client = self.client.clone();
        let logs_sender = self.logs_sender.clone();
        let limit = self.candles_limit;
        thread::spawn(move || match client.get_candles_sync(interval_str(interval), limit) {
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
        });
    }

    fn place_order(&self, _new_order: NewOrder) -> () {
        let _ = self.logs_sender.send(Log::new(
            LogLevel::Warning("NA".to_string(), None),
            format!("Trading is not supported on {}", self.name()).to_string(),
            None,
        ));
    }

    fn cancel_order(&self, _order: Order) -> () {
        let _ = self.logs_sender.send(Log::new(
            LogLevel::Warning("NA".to_string(), None),
            format!("Trading is not supported on {}", self.name()).to_string(),
            None,
        ));
    }
}

impl BinanceSpotExchange {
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
        venue: SpotVenue,
        symbol: String,
        candles_limit: usize,
        orders_sender: Sender<Order>,
        logs_sender: Sender<Log>,
        access_key: Option<String>,
        secret_key: Option<String>,
    ) -> Self {
        let client = Arc::new(BinanceClient::new(
            venue,
            symbol.clone(),
            access_key.clone(),
            secret_key.clone(),
        ));

        Self {
            name: venue.name(),
            symbol,
            candles_limit,
            logs_sender,
            orders_sender,
            shared_candles_state: None,
            client,
            stop_tx: None,
            handle: None,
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
