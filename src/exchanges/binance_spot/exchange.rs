use super::client::BinanceClient;
use super::market_stream::start_market_stream;
use super::venue::SpotVenue;
use crate::exchanges::base::exchange::Exchange;
use crate::exchanges::base::runner::StreamRunner;
use crate::exchanges::binance_base::klines::interval_str;
use crate::models::{
    Interval, Log, LogLevel, NewOrder, Order, SharedCandlesState, SharedState, Symbol,
};
use crate::utils::retry::run_forever;
use rust_decimal::Decimal;
use std::sync::{Arc, mpsc::Sender};
use std::thread;

pub struct BinanceSpotExchange {
    name: &'static str,
    symbol: String,
    candles_limit: usize,
    logs_sender: Sender<Log>,
    shared_candles_state: Option<SharedCandlesState>,
    client: Arc<BinanceClient>,
    runner: StreamRunner,
}

impl Exchange for BinanceSpotExchange {
    fn name(&self) -> &str {
        self.name
    }

    fn start(&mut self, interval: Interval) -> anyhow::Result<(Symbol, SharedState)> {
        let symbol = self.client.get_symbol_sync()?;
        symbol.validate().map_err(anyhow::Error::msg)?;

        let shared_state = SharedState::new(self.candles_limit, interval);
        self.shared_candles_state = Some(shared_state.candles.clone());

        self.load_history_sync(interval)?;

        let symbol_clone = self.symbol.clone();
        let state = shared_state.clone();
        let logs_sender = self.logs_sender.clone();
        let client = self.client.clone();
        self.runner.start(self.logs_sender.clone(), async move {
            run_forever("MARKET", &logs_sender, || {
                start_market_stream(
                    &client,
                    &symbol_clone,
                    500,
                    state.candles.clone(),
                    state.order_book.clone(),
                    state.order_flow.clone(),
                )
            })
            .await
        });

        Ok((symbol, shared_state))
    }

    fn stop(&mut self) {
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

    fn place_order(&self, _new_order: NewOrder) {
        let _ = self.logs_sender.send(Log::new(
            LogLevel::Warning,
            format!("Trading is not supported on {}", self.name()).to_string(),
            None,
        ));
    }

    fn cancel_order(&self, _order: Order) {
        let _ = self.logs_sender.send(Log::new(
            LogLevel::Warning,
            format!("Trading is not supported on {}", self.name()).to_string(),
            None,
        ));
    }

    fn exit_position(&self, _open_orders: Vec<Order>, _position: Decimal) {
        let _ = self.logs_sender.send(Log::new(
            LogLevel::Warning,
            format!("Trading is not supported on {}", self.name()),
            None,
        ));
    }
}

impl BinanceSpotExchange {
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
        venue: SpotVenue,
        symbol: String,
        candles_limit: usize,
        logs_sender: Sender<Log>,
    ) -> Self {
        let runner = StreamRunner::new();
        let client = Arc::new(BinanceClient::new(venue, symbol.clone(), runner.handle()));

        Self {
            name: venue.name(),
            symbol,
            candles_limit,
            logs_sender,
            shared_candles_state: None,
            client,
            runner,
        }
    }
}
