use crate::exchanges::binance_base::errors::Result;
use crate::exchanges::binance_base::rest::BinanceRest;
use crate::models::{Candle, Symbol};
use tokio::runtime::Handle;

use super::venue::SpotVenue;

pub struct BinanceClient {
    rest: BinanceRest,
    venue: SpotVenue,
    /// The exchange's runtime, for the blocking wrappers.
    runtime: Handle,
}

// https://developers.binance.com/docs/binance-spot-api-docs/rest-api/general-endpoints#exchange-information
// https://docs.binance.us/#exchange-information
impl BinanceClient {
    pub fn new(venue: SpotVenue, symbol: String, runtime: Handle) -> Self {
        Self {
            rest: BinanceRest::new(venue.rest_url(), "/api/v3", symbol),
            venue,
            runtime,
        }
    }

    pub fn venue(&self) -> SpotVenue {
        self.venue
    }

    pub fn rest(&self) -> &BinanceRest {
        &self.rest
    }

    /// Unparsable filters stay zero; `Symbol::validate` rejects them.
    pub async fn get_symbol(&self) -> Result<Symbol> {
        let params: Vec<(&str, &str)> = vec![("symbol", self.rest.symbol())];
        let info = self.rest.get_symbol_info(Some(&params)).await?;
        info.to_symbol(self.rest.symbol(), |_, v| Ok(v.parse().unwrap_or_default()))
    }

    pub fn get_symbol_sync(&self) -> Result<Symbol> {
        self.runtime.block_on(self.get_symbol())
    }

    pub fn get_candles_sync(&self, interval: &str, limit: usize) -> Result<Vec<Candle>> {
        self.runtime
            .block_on(self.rest.get_candles(interval, limit))
    }
}
