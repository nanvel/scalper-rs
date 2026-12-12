use crate::exchanges::base::USER_AGENT;
use crate::exchanges::binance_base::auth::{build_signed_query, get_timestamp};
use crate::exchanges::binance_base::errors::{BinanceError, Result};
use crate::models::{Candle, Symbol, Timestamp};
use reqwest::{Client, Response};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::str::FromStr;
use tokio::runtime::Runtime;

use super::venue::SpotVenue;

pub struct BinanceClient {
    client: Client,
    venue: SpotVenue,
    symbol: String,
    access_key: Option<String>,
    secret_key: Option<String>,
    runtime: Runtime,
}

// https://developers.binance.com/docs/binance-spot-api-docs/rest-api/general-endpoints#exchange-information
// https://docs.binance.us/#exchange-information
impl BinanceClient {
    pub fn new(
        venue: SpotVenue,
        symbol: String,
        access_key: Option<String>,
        secret_key: Option<String>,
    ) -> Self {
        Self {
            client: Client::builder().user_agent(USER_AGENT).build().unwrap(),
            venue,
            symbol,
            access_key,
            secret_key,
            runtime: Runtime::new().expect("Failed to create BinanceClient Tokio runtime"),
        }
    }

    pub fn venue(&self) -> SpotVenue {
        self.venue
    }

    pub fn has_auth(&self) -> bool {
        self.access_key.is_some() && self.secret_key.is_some()
    }

    async fn handle_response<T: DeserializeOwned>(&self, response: Response) -> Result<T> {
        let status = response.status();
        let text = response.text().await?;

        if status.is_success() {
            serde_json::from_str(&text).map_err(|e| {
                BinanceError::ParseError(format!("Failed to parse response: {}. Body: {}", e, text))
            })
        } else {
            if let Ok(api_error) = serde_json::from_str::<ApiError>(&text) {
                Err(BinanceError::ApiError {
                    code: api_error.code,
                    msg: api_error.msg,
                })
            } else {
                Err(BinanceError::ApiError {
                    code: status.as_u16() as i32,
                    msg: text,
                })
            }
        }
    }

    async fn get_public<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: Option<&[(&str, &str)]>,
    ) -> Result<T> {
        let mut url = format!("{}{}", self.venue.rest_url(), endpoint);

        if let Some(params) = params {
            let query = params
                .iter()
                .map(|(k, v)| format!("{}={}", k, v))
                .collect::<Vec<_>>()
                .join("&");
            url.push_str(&format!("?{}", query));
        }

        let response = self.client.get(&url).send().await?;
        self.handle_response(response).await
    }

    async fn get_signed<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: Option<Vec<(&str, String)>>,
    ) -> Result<T> {
        let access_key = self
            .access_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("API key not set".to_string()))?;
        let secret_key = self
            .secret_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("Secret key not set".to_string()))?;

        let timestamp = get_timestamp().to_string();
        let mut all_params = params.unwrap_or_default();
        all_params.push(("timestamp", timestamp));

        let params_ref: Vec<(&str, &str)> =
            all_params.iter().map(|(k, v)| (*k, v.as_str())).collect();

        let query = build_signed_query(&params_ref, secret_key);
        let url = format!("{}{}?{}", self.venue.rest_url(), endpoint, query);

        let response = self
            .client
            .get(&url)
            .header("X-MBX-APIKEY", access_key)
            .send()
            .await?;

        self.handle_response(response).await
    }

    async fn post_signed<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: Vec<(&str, String)>,
    ) -> Result<T> {
        let access_key = self
            .access_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("API key not set".to_string()))?;
        let secret_key = self
            .secret_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("Secret key not set".to_string()))?;

        let timestamp = get_timestamp().to_string();
        let mut all_params = params;
        all_params.push(("timestamp", timestamp));

        let params_ref: Vec<(&str, &str)> =
            all_params.iter().map(|(k, v)| (*k, v.as_str())).collect();

        let query = build_signed_query(&params_ref, secret_key);
        let url = format!("{}{}?{}", self.venue.rest_url(), endpoint, query);

        let response = self
            .client
            .post(&url)
            .header("X-MBX-APIKEY", access_key)
            .send()
            .await?;

        self.handle_response(response).await
    }

    async fn put_signed<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: Vec<(&str, String)>,
    ) -> Result<T> {
        let access_key = self
            .access_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("API key not set".to_string()))?;
        let secret_key = self
            .secret_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("Secret key not set".to_string()))?;

        let timestamp = get_timestamp().to_string();
        let mut all_params = params;
        all_params.push(("timestamp", timestamp));

        let params_ref: Vec<(&str, &str)> =
            all_params.iter().map(|(k, v)| (*k, v.as_str())).collect();

        let query = build_signed_query(&params_ref, secret_key);
        let url = format!("{}{}?{}", self.venue.rest_url(), endpoint, query);

        let response = self
            .client
            .put(&url)
            .header("X-MBX-APIKEY", access_key)
            .send()
            .await?;

        self.handle_response(response).await
    }

    async fn delete_signed<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: Vec<(&str, String)>,
    ) -> Result<T> {
        let access_key = self
            .access_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("API key not set".to_string()))?;
        let secret_key = self
            .secret_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("Secret key not set".to_string()))?;

        let timestamp = get_timestamp().to_string();
        let mut all_params = params;
        all_params.push(("timestamp", timestamp));

        let params_ref: Vec<(&str, &str)> =
            all_params.iter().map(|(k, v)| (*k, v.as_str())).collect();

        let query = build_signed_query(&params_ref, secret_key);
        let url = format!("{}{}?{}", self.venue.rest_url(), endpoint, query);

        let response = self
            .client
            .delete(&url)
            .header("X-MBX-APIKEY", access_key)
            .send()
            .await?;

        self.handle_response(response).await
    }

    async fn post_with_api_key<T: DeserializeOwned>(&self, endpoint: &str) -> Result<T> {
        let access_key = self
            .access_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("API key not set".to_string()))?;

        let url = format!("{}{}", self.venue.rest_url(), endpoint);

        let response = self
            .client
            .post(&url)
            .header("X-MBX-APIKEY", access_key)
            .send()
            .await?;

        self.handle_response(response).await
    }

    async fn put_with_api_key<T: DeserializeOwned>(&self, endpoint: &str) -> Result<T> {
        let access_key = self
            .access_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("API key not set".to_string()))?;

        let url = format!("{}{}", self.venue.rest_url(), endpoint);

        let response = self
            .client
            .put(&url)
            .header("X-MBX-APIKEY", access_key)
            .send()
            .await?;

        self.handle_response(response).await
    }

    // === Public API endpoints ===

    pub async fn get_symbol(&self) -> Result<Symbol> {
        let params: Vec<(&str, &str)> = vec![("symbol", self.symbol.as_str())];
        let exchange_info: ExchangeInfo = self
            .get_public("/api/v3/exchangeInfo", Some(&params))
            .await?;
        for sym in exchange_info.symbols {
            if sym.symbol.eq_ignore_ascii_case(&self.symbol) {
                return Ok(symbol_from_info(&self.symbol, sym));
            }
        }
        Err(BinanceError::ParseError("Symbol not found".to_string()))
    }

    pub fn get_symbol_sync(&self) -> Result<Symbol> {
        self.runtime.block_on(self.get_symbol())
    }

    pub async fn get_candles(&self, interval: &str, limit: usize) -> Result<Vec<Candle>> {
        let limit_str = limit.to_string();
        let params: Vec<(&str, &str)> = vec![
            ("symbol", self.symbol.as_str()),
            ("interval", interval),
            ("limit", limit_str.as_str()),
        ];
        let data: Vec<serde_json::Value> = self.get_public("/api/v3/klines", Some(&params)).await?;

        let candles: Vec<Candle> = data
            .iter()
            .map(|k| Candle {
                open_time: Timestamp::from_milliseconds(k[0].as_u64().unwrap()),
                open: Decimal::from_str(k[1].as_str().unwrap()).unwrap(),
                high: Decimal::from_str(k[2].as_str().unwrap()).unwrap(),
                low: Decimal::from_str(k[3].as_str().unwrap()).unwrap(),
                close: Decimal::from_str(k[4].as_str().unwrap()).unwrap(),
                volume: Decimal::from_str(k[5].as_str().unwrap()).unwrap(),
            })
            .collect();

        Ok(candles)
    }

    pub fn get_candles_sync(&self, interval: &str, limit: usize) -> Result<Vec<Candle>> {
        self.runtime.block_on(self.get_candles(interval, limit))
    }

    pub async fn get_depth(&self, limit: usize) -> Result<DepthSnapshot> {
        let limit_str = limit.to_string();
        let params: Vec<(&str, &str)> = vec![
            ("symbol", self.symbol.as_str()),
            ("limit", limit_str.as_str()),
        ];

        let result: DepthSnapshot = self.get_public("/api/v3/depth", Some(&params)).await?;

        Ok(result)
    }
}

/// Builds a `Symbol` from exchange info. Unparsable or missing filters stay zero.
fn symbol_from_info(slug: &str, info: SymbolInfo) -> Symbol {
    let mut symbol = Symbol {
        slug: slug.to_string(),
        tick_size: Decimal::ZERO,
        step_size: Decimal::ZERO,
        min_notional: Decimal::ZERO,
    };
    for filter in info.filters {
        match filter {
            Filter::PriceFilter { tick_size } => {
                symbol.tick_size = tick_size.parse().unwrap_or_default();
            }
            Filter::MinNotional { min_notional } => {
                symbol.min_notional = min_notional.parse().unwrap_or_default();
            }
            Filter::LotSize { step_size } => {
                symbol.step_size = step_size.parse().unwrap_or_default();
            }
            Filter::Other => {}
        }
    }
    symbol
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiError {
    pub code: i32,
    pub msg: String,
}

#[derive(Deserialize)]
pub struct ExchangeInfo {
    pub symbols: Vec<SymbolInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolInfo {
    pub symbol: String,
    pub filters: Vec<Filter>,
}

#[derive(Deserialize)]
#[serde(tag = "filterType")]
pub enum Filter {
    #[serde(rename = "PRICE_FILTER")]
    PriceFilter {
        #[serde(rename = "tickSize")]
        tick_size: String,
    },
    #[serde(rename = "NOTIONAL", alias = "MIN_NOTIONAL")]
    MinNotional {
        #[serde(rename = "minNotional")]
        min_notional: String,
    },
    #[serde(rename = "LOT_SIZE")]
    LotSize {
        #[serde(rename = "stepSize")]
        step_size: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
pub struct DepthSnapshot {
    #[serde(rename = "lastUpdateId")]
    pub last_update_id: u64,
    pub bids: Vec<[String; 2]>,
    pub asks: Vec<[String; 2]>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exchanges::binance_spot::venue::SpotVenue;

    fn info(filter_type: &str) -> SymbolInfo {
        serde_json::from_value(serde_json::json!({
            "symbol": "BTCUSDT",
            "filters": [
                {"filterType": "PRICE_FILTER", "tickSize": "0.01"},
                {"filterType": "LOT_SIZE", "stepSize": "0.00001"},
                {"filterType": filter_type, "minNotional": "5.00"}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn parses_notional_filter() {
        let s = symbol_from_info("BTCUSDT", info("NOTIONAL"));
        assert_eq!(s.min_notional, Decimal::from(5));
        assert_eq!(s.tick_size, Decimal::from_str("0.01").unwrap());
        assert_eq!(s.step_size, Decimal::from_str("0.00001").unwrap());
    }

    #[test]
    fn parses_min_notional_filter() {
        let s = symbol_from_info("BTCUSDT", info("MIN_NOTIONAL"));
        assert_eq!(s.min_notional, Decimal::from(5));
    }

    #[test]
    fn venue_urls() {
        assert_eq!(SpotVenue::Global.name(), "Binance Spot");
        assert_eq!(SpotVenue::Us.name(), "Binance.US Spot");
        assert_eq!(SpotVenue::Global.rest_url(), "https://api.binance.com");
        assert_eq!(SpotVenue::Us.rest_url(), "https://api.binance.us");
        assert_eq!(SpotVenue::Global.ws_url(), "wss://stream.binance.com:9443");
        assert_eq!(SpotVenue::Us.ws_url(), "wss://stream.binance.us:9443");
    }
}
