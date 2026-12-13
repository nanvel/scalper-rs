//! Public REST endpoints shared by the Binance spot and USD-M futures APIs.
//! Only the host and the API path prefix differ between venues.

use super::errors::{BinanceError, Result};
use super::klines::parse_kline_rows;
use super::market_stream::DepthSnapshot;
use crate::exchanges::base::http_client;
use crate::models::{Candle, Symbol};
use reqwest::{Client, RequestBuilder, Response};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// Unauthenticated client for one symbol on one Binance venue.
pub struct BinanceRest {
    client: Client,
    base_url: &'static str,
    api_path: &'static str,
    symbol: String,
}

impl BinanceRest {
    /// `base_url` is the host (`https://api.binance.com`), `api_path` the versioned
    /// prefix of the market endpoints (`/api/v3`, `/fapi/v1`).
    pub fn new(base_url: &'static str, api_path: &'static str, symbol: String) -> Self {
        Self {
            client: http_client(),
            base_url,
            api_path,
            symbol,
        }
    }

    pub fn base_url(&self) -> &'static str {
        self.base_url
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Sends a request built on the shared HTTP client and decodes the response.
    pub async fn send<T: DeserializeOwned>(
        &self,
        build: impl FnOnce(&Client) -> RequestBuilder,
    ) -> Result<T> {
        let response = build(&self.client).send().await?;
        handle_response(response).await
    }

    /// GET `base_url + endpoint` with `params` as the query string.
    pub async fn get_public<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: Option<&[(&str, &str)]>,
    ) -> Result<T> {
        let mut url = format!("{}{}", self.base_url, endpoint);

        if let Some(params) = params {
            let query = params
                .iter()
                .map(|(k, v)| format!("{}={}", k, v))
                .collect::<Vec<_>>()
                .join("&");
            url.push_str(&format!("?{}", query));
        }

        self.send(|c| c.get(&url)).await
    }

    /// Exchange info entry for this symbol. `params` go to the `exchangeInfo` request.
    pub async fn get_symbol_info(&self, params: Option<&[(&str, &str)]>) -> Result<SymbolInfo> {
        let endpoint = format!("{}/exchangeInfo", self.api_path);
        let exchange_info: ExchangeInfo = self.get_public(&endpoint, params).await?;
        exchange_info
            .symbols
            .into_iter()
            .find(|s| s.symbol.eq_ignore_ascii_case(&self.symbol))
            .ok_or_else(|| BinanceError::ParseError("Symbol not found".to_string()))
    }

    pub async fn get_candles(&self, interval: &str, limit: usize) -> Result<Vec<Candle>> {
        let limit_str = limit.to_string();
        let params: Vec<(&str, &str)> = vec![
            ("symbol", self.symbol.as_str()),
            ("interval", interval),
            ("limit", limit_str.as_str()),
        ];
        let endpoint = format!("{}/klines", self.api_path);
        let data: Vec<serde_json::Value> = self.get_public(&endpoint, Some(&params)).await?;

        parse_kline_rows(&data)
    }

    pub async fn get_depth(&self, limit: usize) -> Result<DepthSnapshot> {
        let limit_str = limit.to_string();
        let params: Vec<(&str, &str)> = vec![
            ("symbol", self.symbol.as_str()),
            ("limit", limit_str.as_str()),
        ];
        let endpoint = format!("{}/depth", self.api_path);
        self.get_public(&endpoint, Some(&params)).await
    }
}

/// Decodes a success body as `T`, or turns an error body into `BinanceError::ApiError`.
async fn handle_response<T: DeserializeOwned>(response: Response) -> Result<T> {
    let status = response.status();
    let text = response.text().await?;

    if status.is_success() {
        serde_json::from_str(&text).map_err(|e| {
            BinanceError::ParseError(format!("Failed to parse response: {}. Body: {}", e, text))
        })
    } else if let Ok(api_error) = serde_json::from_str::<ApiError>(&text) {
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

#[derive(Debug, Clone, Deserialize)]
struct ApiError {
    code: i32,
    msg: String,
}

#[derive(Deserialize)]
struct ExchangeInfo {
    symbols: Vec<SymbolInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolInfo {
    pub symbol: String,
    pub filters: Vec<Filter>,
}

impl SymbolInfo {
    /// Builds a `Symbol` named `slug`. Missing filters stay zero; `parse` decides
    /// what an unparsable filter value means (the venues differ).
    pub fn to_symbol(
        &self,
        slug: &str,
        parse: impl Fn(&str, &str) -> Result<Decimal>,
    ) -> Result<Symbol> {
        let mut symbol = Symbol {
            slug: slug.to_string(),
            tick_size: Decimal::ZERO,
            step_size: Decimal::ZERO,
            min_notional: Decimal::ZERO,
        };
        for filter in &self.filters {
            match filter {
                Filter::Price { tick_size } => {
                    symbol.tick_size = parse("tick_size", tick_size)?;
                }
                Filter::Notional { min_notional } => {
                    symbol.min_notional = parse("notional", min_notional)?;
                }
                Filter::LotSize { step_size } => {
                    symbol.step_size = parse("step_size", step_size)?;
                }
                Filter::Other => {}
            }
        }
        Ok(symbol)
    }
}

#[derive(Deserialize)]
#[serde(tag = "filterType")]
pub enum Filter {
    #[serde(rename = "PRICE_FILTER")]
    Price {
        #[serde(rename = "tickSize")]
        tick_size: String,
    },
    /// Spot sends `NOTIONAL` (or legacy `MIN_NOTIONAL`) with `minNotional`;
    /// USD-M futures sends `MIN_NOTIONAL` with `notional`.
    #[serde(rename = "NOTIONAL", alias = "MIN_NOTIONAL")]
    Notional {
        #[serde(rename = "minNotional", alias = "notional")]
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn info(filter_type: &str, key: &str) -> SymbolInfo {
        serde_json::from_value(serde_json::json!({
            "symbol": "BTCUSDT",
            "filters": [
                {"filterType": "PRICE_FILTER", "tickSize": "0.01"},
                {"filterType": "LOT_SIZE", "stepSize": "0.00001"},
                {"filterType": "MAX_NUM_ORDERS", "limit": 200},
                {"filterType": filter_type, key: "5.00"}
            ]
        }))
        .unwrap()
    }

    fn strict(_: &str, v: &str) -> Result<Decimal> {
        v.parse()
            .map_err(|_| BinanceError::ParseError(v.to_string()))
    }

    #[test]
    fn parses_notional_filter_variants() {
        for (filter_type, key) in [
            ("NOTIONAL", "minNotional"),     // spot
            ("MIN_NOTIONAL", "minNotional"), // legacy spot
            ("MIN_NOTIONAL", "notional"),    // USD-M futures
        ] {
            let s = info(filter_type, key).to_symbol("BTCUSDT", strict).unwrap();
            assert_eq!(s.slug, "BTCUSDT");
            assert_eq!(s.min_notional, Decimal::from(5), "{filter_type}/{key}");
            assert_eq!(s.tick_size, Decimal::from_str("0.01").unwrap());
            assert_eq!(s.step_size, Decimal::from_str("0.00001").unwrap());
        }
    }

    #[test]
    fn to_symbol_propagates_parse_errors() {
        let mut i = info("NOTIONAL", "minNotional");
        i.filters.push(Filter::Price {
            tick_size: "abc".to_string(),
        });
        assert!(matches!(
            i.to_symbol("BTCUSDT", strict),
            Err(BinanceError::ParseError(_))
        ));
    }
}
