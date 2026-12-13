use super::base::exchange::Exchange;
use super::binance_spot::{BinanceSpotExchange, SpotVenue};
use super::binance_usd_futures::{BinanceUSDFuturesExchange, Fees};
use crate::models::Config;
use crate::models::{Log, Order};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::Sender;

/// The supported exchanges, by the name used on the command line (`--exchange`) and in
/// the config file (`exchange = "..."`). An unknown name fails to parse, listing these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
// Variant names are the CLI / config values, so they share the `binance` prefix.
#[allow(clippy::enum_variant_names)]
pub enum ExchangeKind {
    #[default]
    BinanceUsdFutures,
    BinanceSpot,
    BinanceUsSpot,
}

pub struct ExchangeFactory;

impl ExchangeFactory {
    pub fn create(
        kind: ExchangeKind,
        symbol: String,
        candles_limit: usize,
        config: &Config,
        logs_sender: Sender<Log>,
        orders_sender: Sender<Order>,
    ) -> Box<dyn Exchange> {
        match kind {
            ExchangeKind::BinanceUsdFutures => Box::new(BinanceUSDFuturesExchange::new(
                symbol,
                candles_limit,
                orders_sender,
                logs_sender,
                config.binance_access_key.clone(),
                config.binance_secret_key.clone(),
                Fees {
                    maker: config.maker_fee,
                    taker: config.taker_fee,
                },
            )),
            ExchangeKind::BinanceSpot => Box::new(BinanceSpotExchange::new(
                SpotVenue::Global,
                symbol,
                candles_limit,
                logs_sender,
            )),
            ExchangeKind::BinanceUsSpot => Box::new(BinanceSpotExchange::new(
                SpotVenue::Us,
                symbol,
                candles_limit,
                logs_sender,
            )),
        }
    }
}
