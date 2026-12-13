use crate::exchanges::base::http_client;
use crate::exchanges::binance_base::auth::{build_signed_query, get_timestamp};
use crate::exchanges::binance_base::errors::{BinanceError, Result};
use crate::exchanges::binance_base::klines::parse_kline_rows;
use crate::models::{
    Candle, NewOrder, Order, OrderSide, OrderStatus, OrderType, Symbol, Timestamp,
};
use reqwest::{Client, Method, Response};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::runtime::Runtime;

const BASE_URL: &str = "https://fapi.binance.com";
/// Milliseconds a signed request stays valid after its timestamp.
const RECV_WINDOW: &str = "5000";

/// Parses a numeric exchange-info filter value.
fn parse_filter(name: &str, value: &str) -> Result<Decimal> {
    value
        .parse()
        .map_err(|_| BinanceError::ParseError(format!("Invalid {}: {:?}", name, value)))
}

/// Commission rates used to estimate fees per order.
#[derive(Clone, Copy, Debug)]
pub struct Fees {
    pub maker: Decimal,
    pub taker: Decimal,
}

impl Fees {
    /// LIMIT orders pay the maker rate, everything else the taker rate.
    pub fn rate(&self, order_type: &str) -> Decimal {
        match order_type {
            "LIMIT" => self.maker,
            _ => self.taker,
        }
    }
}

pub fn parse_order_status(s: &str) -> OrderStatus {
    match s {
        "NEW" | "PARTIALLY_FILLED" => OrderStatus::Pending,
        "FILLED" => OrderStatus::Filled,
        _ => OrderStatus::Canceled,
    }
}

/// Request parameters for a MARKET or LIMIT order. STOP orders go through the algo endpoint.
fn order_params(symbol: &str, order: &NewOrder) -> Result<Vec<(&'static str, String)>> {
    let order_side = match order.order_side {
        OrderSide::Buy => "BUY",
        OrderSide::Sell => "SELL",
    };
    let order_type = match order.order_type {
        OrderType::Market => "MARKET",
        OrderType::Limit => "LIMIT",
        OrderType::Stop => {
            return Err(BinanceError::InvalidParameter(
                "Use place_stop_order for STOP orders".to_string(),
            ));
        }
    };

    let mut params = vec![
        ("symbol", symbol.to_string()),
        ("side", order_side.to_string()),
        ("type", order_type.to_string()),
        ("quantity", order.quantity.to_string()),
        ("newOrderRespType", "RESULT".to_string()),
    ];

    if order.order_type == OrderType::Limit {
        let price = order.price.ok_or_else(|| {
            BinanceError::InvalidParameter("Limit order requires a price".to_string())
        })?;
        params.push(("price", price.to_string()));
        params.push(("timeInForce", "GTC".to_string()));
    }

    if order.reduce_only {
        params.push(("reduceOnly", "true".to_string()));
    }

    Ok(params)
}

pub struct BinanceClient {
    client: Client,
    symbol: String,
    access_key: Option<String>,
    secret_key: Option<String>,
    fees: Fees,
    runtime: Runtime,
}

impl BinanceClient {
    pub fn new(
        symbol: String,
        access_key: Option<String>,
        secret_key: Option<String>,
        fees: Fees,
    ) -> Self {
        Self {
            fees,
            client: http_client(),
            symbol,
            access_key,
            secret_key,
            runtime: Runtime::new().expect("Failed to create BinanceClient Tokio runtime"),
        }
    }

    pub fn fees(&self) -> &Fees {
        &self.fees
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
        let mut url = format!("{}{}", BASE_URL, endpoint);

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

    /// Builds a signed URL: params, then `recvWindow` and `timestamp`, then the signature.
    fn signed_url(&self, endpoint: &str, params: Vec<(&str, String)>) -> Result<String> {
        let secret_key = self
            .secret_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("Secret key not set".to_string()))?;

        let mut all_params = params;
        all_params.push(("recvWindow", RECV_WINDOW.to_string()));
        all_params.push(("timestamp", get_timestamp().to_string()));

        let params_ref: Vec<(&str, &str)> =
            all_params.iter().map(|(k, v)| (*k, v.as_str())).collect();

        let query = build_signed_query(&params_ref, secret_key);
        Ok(format!("{}{}?{}", BASE_URL, endpoint, query))
    }

    async fn send_signed<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        endpoint: &str,
        params: Vec<(&str, String)>,
    ) -> Result<T> {
        let access_key = self
            .access_key
            .as_ref()
            .ok_or_else(|| BinanceError::AuthError("API key not set".to_string()))?;
        let url = self.signed_url(endpoint, params)?;

        let response = self
            .client
            .request(method, &url)
            .header("X-MBX-APIKEY", access_key)
            .send()
            .await?;

        self.handle_response(response).await
    }

    // === Public API endpoints ===

    pub async fn get_symbol(&self) -> Result<Symbol> {
        let exchange_info: ExchangeInfo = self.get_public("/fapi/v1/exchangeInfo", None).await?;
        for sym in exchange_info.symbols {
            if sym.symbol.eq_ignore_ascii_case(&self.symbol) {
                let mut t_s = Decimal::ZERO;
                let mut s_s = Decimal::ZERO;
                let mut m_n = Decimal::ZERO;
                for filter in sym.filters {
                    match filter {
                        Filter::Price { tick_size } => {
                            t_s = parse_filter("tick_size", &tick_size)?;
                        }
                        Filter::MinNotional { notional } => {
                            m_n = parse_filter("notional", &notional)?;
                        }
                        Filter::LotSize { step_size } => {
                            s_s = parse_filter("step_size", &step_size)?;
                        }
                        _ => {}
                    }
                }
                return Ok(Symbol {
                    slug: self.symbol.clone(),
                    tick_size: t_s,
                    step_size: s_s,
                    min_notional: m_n,
                });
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
        let data: Vec<serde_json::Value> =
            self.get_public("/fapi/v1/klines", Some(&params)).await?;

        parse_kline_rows(&data)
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

        let result: DepthSnapshot = self.get_public("/fapi/v1/depth", Some(&params)).await?;

        Ok(result)
    }

    pub async fn get_open_interest(&self) -> Result<(Timestamp, Decimal)> {
        let params: Vec<(&str, &str)> = vec![("symbol", self.symbol.as_str())];

        let resp: OpenInterestCurrentEntry = self
            .get_public("/fapi/v1/openInterest", Some(&params))
            .await?;

        Ok((
            Timestamp::from_milliseconds(resp.timestamp),
            resp.open_interest,
        ))
    }

    pub async fn get_open_interest_hist(&self) -> Result<Vec<(Timestamp, Decimal)>> {
        let params: Vec<(&str, &str)> = vec![
            ("symbol", self.symbol.as_str()),
            ("period", "5m"),
            ("limit", "500"),
        ];

        let resp: Vec<OpenInterestHistEntry> = self
            .get_public("/futures/data/openInterestHist", Some(&params))
            .await?;

        let result = resp
            .into_iter()
            .map(|entry| {
                (
                    Timestamp::from_milliseconds(entry.timestamp),
                    entry.open_interest,
                )
            })
            .collect();

        Ok(result)
    }

    // === Private API endpoints (require authentication) ===

    pub async fn get_order(&self, order_id: &str) -> Result<Order> {
        let params = vec![
            ("symbol", self.symbol.clone()),
            ("orderId", order_id.to_string()),
        ];
        let resp: BinanceOrder = self
            .send_signed(Method::GET, "/fapi/v1/order", params)
            .await?;

        let order_type = match resp.order_type.as_str() {
            "MARKET" => OrderType::Market,
            "LIMIT" => OrderType::Limit,
            "STOP_MARKET" => OrderType::Stop,
            _ => return Err(BinanceError::ParseError("Unknown order type".to_string())),
        };

        let order_side = match resp.order_side.as_str() {
            "BUY" => OrderSide::Buy,
            "SELL" => OrderSide::Sell,
            _ => return Err(BinanceError::ParseError("Unknown order side".to_string())),
        };

        let order_status = parse_order_status(&resp.status);

        let price = match &order_type {
            OrderType::Stop => resp.stop_price,
            _ => resp.price,
        };

        Ok(Order {
            id: resp.order_id.to_string(),
            order_type,
            order_side,
            order_status,
            quantity: resp.orig_qty,
            executed_quantity: resp.executed_qty,
            price,
            average_price: resp.avg_price().unwrap_or(Decimal::ZERO),
            commission: resp.commission(&self.fees),
            timestamp: Timestamp::from_milliseconds(resp.update_time),
            is_update: false,
        })
    }

    pub fn get_order_sync(&self, order_id: &str) -> Result<Order> {
        self.runtime.block_on(self.get_order(order_id))
    }

    pub async fn place_order(&self, order: NewOrder) -> Result<Order> {
        let params = order_params(&self.symbol, &order)?;
        let resp: BinanceOrder = self
            .send_signed(Method::POST, "/fapi/v1/order", params)
            .await?;

        let mut order_status = parse_order_status(&resp.status);

        if resp.avg_price().is_none() {
            // Executed, but the response has no fill price. Ask for the order itself;
            // if that does not help either, keep it pending so the fill from the order
            // updates stream (which carries the price) replaces it.
            if let Ok(fetched) = self.get_order(&resp.order_id.to_string()).await
                && (fetched.executed_quantity.is_zero() || fetched.average_price > Decimal::ZERO)
            {
                return Ok(fetched);
            }
            order_status = OrderStatus::Pending;
        }

        Ok(Order {
            id: resp.order_id.to_string(),
            order_type: order.order_type.clone(),
            order_side: order.order_side,
            order_status,
            quantity: resp.orig_qty,
            executed_quantity: resp.executed_qty,
            price: match &order.order_type {
                OrderType::Stop => resp.stop_price,
                _ => resp.price,
            },
            average_price: resp.avg_price().unwrap_or(Decimal::ZERO),
            commission: resp.commission(&self.fees),
            timestamp: Timestamp::from_milliseconds(resp.update_time),
            is_update: false,
        })
    }

    pub fn place_order_sync(&self, order: NewOrder) -> Result<Order> {
        self.runtime.block_on(self.place_order(order))
    }

    pub async fn cancel_order(&self, order: &Order) -> Result<Order> {
        let params = vec![
            ("symbol", self.symbol.clone()),
            ("orderId", order.id.to_string()),
        ];
        let resp: BinanceOrder = self
            .send_signed(Method::DELETE, "/fapi/v1/order", params)
            .await?;

        let order_type = match resp.order_type.as_str() {
            "MARKET" => OrderType::Market,
            "LIMIT" => OrderType::Limit,
            "STOP_MARKET" => {
                return Err(BinanceError::InvalidParameter(
                    "Use cancel_stop_order for STOP_MARKET orders".to_string(),
                ));
            }
            _ => return Err(BinanceError::ParseError("Unknown order type".to_string())),
        };

        let order_side = match resp.order_side.as_str() {
            "BUY" => OrderSide::Buy,
            "SELL" => OrderSide::Sell,
            _ => return Err(BinanceError::ParseError("Unknown order side".to_string())),
        };

        Ok(Order {
            id: resp.order_id.to_string(),
            order_type,
            order_side,
            order_status: parse_order_status(&resp.status),
            quantity: resp.orig_qty,
            executed_quantity: resp.executed_qty,
            price: resp.price,
            average_price: resp.avg_price().unwrap_or(Decimal::ZERO),
            commission: resp.commission(&self.fees),
            timestamp: Timestamp::from_milliseconds(resp.update_time),
            is_update: false,
        })
    }

    pub fn cancel_order_sync(&self, order: &Order) -> Result<Order> {
        self.runtime.block_on(self.cancel_order(order))
    }

    pub async fn place_stop_order(&self, order: NewOrder) -> Result<Order> {
        let order_side = match order.order_side {
            OrderSide::Buy => "BUY",
            OrderSide::Sell => "SELL",
        };

        let trigger_price = order.price.ok_or_else(|| {
            BinanceError::InvalidParameter("Stop order requires a trigger price".to_string())
        })?;

        let params = vec![
            ("algoType", "CONDITIONAL".to_string()),
            ("symbol", self.symbol.clone()),
            ("side", order_side.to_string()),
            ("type", "STOP_MARKET".to_string()),
            ("quantity", order.quantity.to_string()),
            ("triggerPrice", trigger_price.to_string()),
        ];

        let resp: BinanceStopOrder = self
            .send_signed(Method::POST, "/fapi/v1/algoOrder", params)
            .await?;

        Ok(Order {
            id: format!("algo-{}", resp.algo_id),
            order_type: order.order_type.clone(),
            order_side: order.order_side,
            order_status: OrderStatus::Pending,
            quantity: order.quantity,
            executed_quantity: Decimal::ZERO,
            price: trigger_price,
            average_price: Decimal::ZERO,
            commission: Decimal::ZERO,
            timestamp: Timestamp::from_milliseconds(resp.update_time),
            is_update: false,
        })
    }

    pub fn place_stop_order_sync(&self, order: NewOrder) -> Result<Order> {
        self.runtime.block_on(self.place_stop_order(order))
    }

    pub async fn cancel_stop_order(&self, order: &Order) -> Result<Order> {
        let algo_id = order
            .id
            .strip_prefix("algo-")
            .ok_or_else(|| BinanceError::ParseError("Invalid algo order ID".to_string()))?;

        let params = vec![
            ("symbol", self.symbol.clone()),
            ("algoId", algo_id.to_string()),
        ];
        let _: BinanceCancelStopOrder = self
            .send_signed(Method::DELETE, "/fapi/v1/algoOrder", params)
            .await?;

        Ok(Order {
            id: order.id.to_string(),
            order_type: order.order_type.clone(),
            order_side: order.order_side.clone(),
            order_status: OrderStatus::Canceled,
            quantity: Decimal::ZERO,
            executed_quantity: Decimal::ZERO,
            price: order.price,
            average_price: Decimal::ZERO,
            commission: Decimal::ZERO,
            timestamp: Timestamp::now(),
            is_update: true,
        })
    }

    pub fn cancel_stop_order_sync(&self, order: &Order) -> Result<Order> {
        self.runtime.block_on(self.cancel_stop_order(order))
    }

    pub async fn create_listen_key(&self) -> Result<String> {
        let listen_key_resp: ListenKey = self
            .send_signed(Method::POST, "/fapi/v1/listenKey", vec![])
            .await?;
        Ok(listen_key_resp.listen_key)
    }

    pub async fn refresh_listen_key(&self) -> Result<()> {
        self.send_signed::<ListenKey>(Method::PUT, "/fapi/v1/listenKey", vec![])
            .await?;
        Ok(())
    }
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
    Price {
        #[serde(rename = "tickSize")]
        tick_size: String,
    },
    #[serde(rename = "MIN_NOTIONAL")]
    MinNotional {
        #[serde(rename = "notional")]
        notional: String,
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
pub struct BinanceOrder {
    #[serde(rename = "orderId")]
    pub order_id: u64,
    pub price: Decimal,
    #[serde(rename = "stopPrice")]
    pub stop_price: Decimal,
    #[serde(rename = "origQty")]
    pub orig_qty: Decimal,
    #[serde(rename = "executedQty")]
    pub executed_qty: Decimal,
    pub status: String,
    #[serde(rename = "type")]
    pub order_type: String,
    #[serde(rename = "side")]
    pub order_side: String,
    /// Binance leaves this out of the new-order response for a resting LIMIT order,
    /// and sometimes for a filled MARKET order too.
    #[serde(rename = "avgPrice", default)]
    avg_price: Option<Decimal>,
    #[serde(rename = "cumQuote", default)]
    cum_quote: Option<Decimal>,
    #[serde(rename = "updateTime")]
    pub update_time: u64,
}

impl BinanceOrder {
    /// Average fill price, or `None` if something executed but the response says
    /// neither `avgPrice` nor `cumQuote`. Never falls back to `price`: it is 0 for
    /// MARKET orders, which would book the fill at price 0.
    pub fn avg_price(&self) -> Option<Decimal> {
        if let Some(avg) = self.avg_price
            && avg > Decimal::ZERO
        {
            return Some(avg);
        }
        if self.executed_qty.is_zero() {
            return Some(Decimal::ZERO);
        }
        self.cum_quote
            .filter(|q| *q > Decimal::ZERO)
            .map(|q| q / self.executed_qty)
    }

    pub fn commission(&self, fees: &Fees) -> Decimal {
        self.executed_qty * self.avg_price().unwrap_or(Decimal::ZERO) * fees.rate(&self.order_type)
    }
}

#[derive(Deserialize)]
pub struct BinanceStopOrder {
    #[serde(rename = "algoId")]
    pub algo_id: u64,
    #[serde(rename = "updateTime")]
    pub update_time: u64,
}

#[derive(Deserialize)]
pub struct BinanceCancelStopOrder {
    #[allow(dead_code)] // only validates the response shape
    #[serde(rename = "algoId")]
    pub algo_id: u64,
}

#[derive(Deserialize)]
struct ListenKey {
    #[serde(rename = "listenKey")]
    listen_key: String,
}

#[derive(Deserialize)]
pub struct DepthSnapshot {
    #[serde(rename = "lastUpdateId")]
    pub last_update_id: u64,
    pub bids: Vec<[String; 2]>,
    pub asks: Vec<[String; 2]>,
}

#[derive(Deserialize)]
struct OpenInterestHistEntry {
    #[serde(rename = "sumOpenInterest")]
    open_interest: Decimal,
    #[serde(rename = "timestamp")]
    timestamp: u64,
}

#[derive(Deserialize)]
struct OpenInterestCurrentEntry {
    #[serde(rename = "openInterest")]
    open_interest: Decimal,
    #[serde(rename = "time")]
    timestamp: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    const NEW_LIMIT_RESPONSE: &str = r#"{"orderId":1,"symbol":"BTCUSDT","status":"NEW","clientOrderId":"x","price":"47981.10","origQty":"0.002","executedQty":"0.000","cumQty":"0.000","timeInForce":"GTC","type":"LIMIT","reduceOnly":false,"closePosition":false,"side":"BUY","positionSide":"BOTH","stopPrice":"0.00","workingType":"CONTRACT_PRICE","priceProtect":false,"origType":"LIMIT","priceMatch":"NONE","selfTradePreventionMode":"EXPIRE_MAKER","goodTillDate":0,"updateTime":1797137414887}"#;

    fn parse(body: &str) -> BinanceOrder {
        serde_json::from_str(body).unwrap()
    }

    fn filled(extra: &str) -> String {
        NEW_LIMIT_RESPONSE
            .replace(r#""executedQty":"0.000""#, r#""executedQty":"0.002""#)
            .replace(r#""updateTime""#, &format!(r#"{}"updateTime""#, extra))
    }

    #[test]
    fn parse_filter_rejects_malformed_values() {
        assert_eq!(
            parse_filter("tick_size", "0.10").unwrap(),
            Decimal::new(10, 2)
        );
        for bad in ["", "abc", "1.2.3"] {
            assert!(matches!(
                parse_filter("tick_size", bad),
                Err(BinanceError::ParseError(_))
            ));
        }
    }

    #[test]
    fn new_limit_order_response_without_avg_price_parses() {
        let resp = parse(NEW_LIMIT_RESPONSE);
        assert_eq!(resp.status, "NEW");
        assert_eq!(resp.avg_price(), Some(Decimal::ZERO));
    }

    #[test]
    fn avg_price_is_used_when_present() {
        let resp = parse(&filled(r#""avgPrice":"47980.00","#));
        assert_eq!(
            resp.avg_price(),
            Some(Decimal::from_str("47980.00").unwrap())
        );
    }

    #[test]
    fn avg_price_comes_from_cum_quote_when_missing_or_zero() {
        let expected = Some(Decimal::from_str("48000").unwrap());
        assert_eq!(
            parse(&filled(r#""cumQuote":"96.000","#)).avg_price(),
            expected
        );
        assert_eq!(
            parse(&filled(r#""avgPrice":"0.00","cumQuote":"96.000","#)).avg_price(),
            expected
        );
    }

    #[test]
    fn executed_order_without_any_fill_price_is_unknown() {
        // A filled MARKET order has price "0.00"; it must not become the fill price.
        let body = filled("").replace(r#""price":"47981.10""#, r#""price":"0.00""#);
        assert_eq!(parse(&body).avg_price(), None);
        assert_eq!(parse(&filled(r#""avgPrice":"0.00","#)).avg_price(), None);
    }

    #[test]
    fn parse_order_status_maps_all_statuses() {
        assert_eq!(parse_order_status("NEW"), OrderStatus::Pending);
        assert_eq!(parse_order_status("PARTIALLY_FILLED"), OrderStatus::Pending);
        assert_eq!(parse_order_status("FILLED"), OrderStatus::Filled);
        assert_eq!(parse_order_status("CANCELED"), OrderStatus::Canceled);
        assert_eq!(parse_order_status("EXPIRED"), OrderStatus::Canceled);
        assert_eq!(parse_order_status("REJECTED"), OrderStatus::Canceled);
    }

    fn new_order(order_type: OrderType, price: Option<&str>) -> NewOrder {
        NewOrder {
            order_type,
            order_side: OrderSide::Buy,
            quantity: Decimal::from_str("0.01").unwrap(),
            price: price.map(|p| Decimal::from_str(p).unwrap()),
            reduce_only: false,
        }
    }

    fn get<'a>(params: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
        params
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn limit_order_params_include_price_and_gtc() {
        let params = order_params("BTCUSDT", &new_order(OrderType::Limit, Some("50000"))).unwrap();
        assert_eq!(get(&params, "symbol"), Some("BTCUSDT"));
        assert_eq!(get(&params, "side"), Some("BUY"));
        assert_eq!(get(&params, "type"), Some("LIMIT"));
        assert_eq!(get(&params, "quantity"), Some("0.01"));
        assert_eq!(get(&params, "price"), Some("50000"));
        assert_eq!(get(&params, "timeInForce"), Some("GTC"));
    }

    #[test]
    fn stop_order_params_are_rejected() {
        assert!(matches!(
            order_params("BTCUSDT", &new_order(OrderType::Stop, Some("1"))),
            Err(BinanceError::InvalidParameter(_))
        ));
    }

    #[test]
    fn limit_without_price_is_rejected() {
        assert!(matches!(
            order_params("BTCUSDT", &new_order(OrderType::Limit, None)),
            Err(BinanceError::InvalidParameter(_))
        ));
    }

    #[test]
    fn reduce_only_order_sends_reduce_only_param() {
        let mut o = new_order(OrderType::Market, None);
        o.reduce_only = true;
        let params = order_params("BTCUSDT", &o).unwrap();
        assert_eq!(get(&params, "reduceOnly"), Some("true"));
        let params = order_params("BTCUSDT", &new_order(OrderType::Market, None)).unwrap();
        assert_eq!(get(&params, "reduceOnly"), None);
    }

    #[test]
    fn signed_url_appends_recv_window_timestamp_and_signature() {
        let client = BinanceClient::new(
            "BTCUSDT".to_string(),
            Some("key".to_string()),
            Some("secret".to_string()),
            Fees {
                maker: Decimal::ZERO,
                taker: Decimal::ZERO,
            },
        );
        let url = client
            .signed_url("/fapi/v1/order", vec![("symbol", "BTCUSDT".to_string())])
            .unwrap();
        assert!(
            url.starts_with(
                "https://fapi.binance.com/fapi/v1/order?symbol=BTCUSDT&recvWindow=5000&timestamp="
            ),
            "{}",
            url
        );
        let (_, signature) = url.rsplit_once("&signature=").unwrap();
        assert_eq!(signature.len(), 64);
        assert!(signature.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
