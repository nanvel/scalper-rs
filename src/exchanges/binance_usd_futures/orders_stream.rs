use super::client::{BinanceClient, Fees, parse_order_status};
use crate::exchanges::binance_base::errors::BinanceError;
use crate::models::{Log, LogLevel, Order, OrderSide, OrderStatus, OrderType, Timestamp};
use futures_util::stream::StreamExt;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::Value;
use std::sync::mpsc::Sender;
use std::time::Duration;
use tokio::time::sleep;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

pub async fn start_orders_stream(
    client: &BinanceClient,
    symbol: &str,
    logs_sender: &Sender<Log>,
    orders_sender: Sender<Order>,
) -> anyhow::Result<()> {
    if !client.has_auth() {
        loop {
            sleep(Duration::from_secs(5)).await;
        }
    }

    let listen_key = match client.create_listen_key().await {
        Ok(listen_key) => listen_key,
        Err(e @ BinanceError::ApiError { .. }) => {
            // Bad or revoked keys: report once and don't hammer the auth endpoint.
            logs_sender
                .send(Log::new(
                    LogLevel::Error("NO FILLS".to_string()),
                    format!("{}", e),
                    None,
                ))
                .ok();
            loop {
                sleep(Duration::from_mins(5)).await;
            }
        }
        Err(e) => return Err(e.into()),
    };

    let (ws_stream, _) = connect_async(user_stream_url(&listen_key)).await?;
    let (_write, mut read) = ws_stream.split();
    logs_sender
        .send(Log::new(
            LogLevel::Info,
            "Order updates stream connected".to_string(),
            None,
        ))
        .ok();

    while let Some(msg) = read.next().await {
        match msg {
            Ok(Message::Text(text)) => {
                let Ok(value) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                // Stream mode wraps events as {"stream": ..., "data": {...}}.
                let value = match value.get("data") {
                    Some(data) if data.is_object() => data.clone(),
                    _ => value,
                };
                if value.get("e").and_then(|v| v.as_str()) != Some("ORDER_TRADE_UPDATE") {
                    continue;
                }

                let candidate = value.get("o").cloned().unwrap_or_else(|| value.clone());

                if let Ok(er) = serde_json::from_value::<ExecutionReport>(candidate)
                    && let Some(sym) = &er.symbol
                    && sym.eq_ignore_ascii_case(symbol)
                    && let Some(order) = parse_execution_report(&er, client.fees())
                {
                    orders_sender.send(order).ok();
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Err(e) => return Err(e.into()),
            _ => {}
        }
    }

    Ok(())
}

/// Account events are only pushed on the `/private` path; the legacy `/ws/<listenKey>`
/// connection still opens but stays silent.
fn user_stream_url(listen_key: &str) -> String {
    format!(
        "wss://fstream.binance.com/private/ws?listenKey={}&events=ORDER_TRADE_UPDATE",
        listen_key
    )
}

/// Converts an ORDER_TRADE_UPDATE payload into an `Order`.
/// Returns `None` for messages the app does not handle (unknown types or sides,
/// missing fields, expired STOP_MARKET orders that turned into MARKET orders).
pub fn parse_execution_report(er: &ExecutionReport, fees: &Fees) -> Option<Order> {
    let order_type_str = er.order_type.as_deref()?;
    let status_str = er.current_order_status.as_deref()?;

    if order_type_str == "STOP_MARKET" && status_str == "EXPIRED" {
        // STOP_MARKET -> MARKET
        return None;
    }

    let order_side = match er.side.as_deref()? {
        "BUY" => OrderSide::Buy,
        "SELL" => OrderSide::Sell,
        _ => return None,
    };

    let order_type = match order_type_str {
        "MARKET" => OrderType::Market,
        "LIMIT" => OrderType::Limit,
        "STOP_MARKET" => OrderType::Stop,
        _ => return None,
    };

    let order_status = parse_order_status(status_str);
    let orig_qty = er.orig_qty?;
    let executed_qty = er.accumulated_executed_qty?;
    let avg_price = er.avg_price?;
    let trade_time = er.trade_time?;

    let price = match order_status {
        OrderStatus::Filled => avg_price,
        OrderStatus::Pending | OrderStatus::Canceled => match order_type {
            OrderType::Stop => er.stop_price?,
            OrderType::Limit => er.price?,
            OrderType::Market => Decimal::ZERO,
        },
    };

    let commission = executed_qty * avg_price * fees.rate(order_type_str);

    // Binance sends "si":0 on regular orders; only a non-zero si is an algo (stop) order.
    let id = match er.algo_order_id.filter(|id| *id != 0) {
        Some(id) => format!("algo-{}", id),
        None => er.order_id?.to_string(),
    };

    Some(Order {
        id,
        order_type,
        order_side,
        order_status,
        quantity: orig_qty,
        executed_quantity: executed_qty,
        price,
        average_price: avg_price,
        commission,
        timestamp: Timestamp::from_milliseconds(trade_time),
        is_update: true,
    })
}

#[derive(Debug, Deserialize, Clone)]
pub struct ExecutionReport {
    #[serde(rename = "s")]
    pub symbol: Option<String>,
    #[serde(rename = "S")]
    pub side: Option<String>,
    #[serde(rename = "o")]
    pub order_type: Option<String>,
    #[serde(rename = "q")]
    pub orig_qty: Option<Decimal>,
    #[serde(rename = "p")]
    pub price: Option<Decimal>,
    #[serde(rename = "X")]
    pub current_order_status: Option<String>,
    #[serde(rename = "i")]
    pub order_id: Option<u64>,
    #[serde(rename = "z")]
    pub accumulated_executed_qty: Option<Decimal>,
    #[serde(rename = "T")]
    pub trade_time: Option<u64>,
    #[serde(rename = "ap")]
    pub avg_price: Option<Decimal>,
    #[serde(rename = "sp")]
    pub stop_price: Option<Decimal>,
    #[serde(rename = "si")]
    pub algo_order_id: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::str::FromStr;

    const FEES: Fees = Fees {
        maker: Decimal::from_parts(2, 0, 0, false, 4),
        taker: Decimal::from_parts(5, 0, 0, false, 4),
    };

    fn report(v: Value) -> ExecutionReport {
        serde_json::from_value(v).unwrap()
    }

    fn base() -> Value {
        json!({"s":"BTCUSDT","o":"MARKET","X":"FILLED","S":"BUY","q":"0.01","z":"0.01","ap":"50000","i":123,"T":1})
    }

    fn with(key: &str, val: Value) -> Value {
        let mut v = base();
        v[key] = val;
        v
    }

    #[test]
    fn user_stream_uses_private_path() {
        assert_eq!(
            user_stream_url("abc"),
            "wss://fstream.binance.com/private/ws?listenKey=abc&events=ORDER_TRADE_UPDATE"
        );
    }

    #[test]
    fn parses_filled_market_order() {
        let o = parse_execution_report(&report(base()), &FEES).unwrap();
        assert_eq!(o.id, "123");
        assert_eq!(o.order_status, OrderStatus::Filled);
        assert_eq!(o.executed_quantity, Decimal::from_str("0.01").unwrap());
        assert_eq!(o.average_price, Decimal::from(50000));
        assert!(o.is_update);
    }

    #[test]
    fn unknown_order_type_is_ignored() {
        assert!(
            parse_execution_report(&report(with("o", json!("TAKE_PROFIT_MARKET"))), &FEES)
                .is_none()
        );
    }

    #[test]
    fn unknown_side_is_ignored() {
        assert!(parse_execution_report(&report(with("S", json!("X"))), &FEES).is_none());
    }

    #[test]
    fn missing_avg_price_is_ignored() {
        let mut v = base();
        v.as_object_mut().unwrap().remove("ap");
        assert!(parse_execution_report(&report(v), &FEES).is_none());
    }

    #[test]
    fn canceled_limit_order_maps_to_canceled() {
        let mut v = base();
        v["o"] = json!("LIMIT");
        v["X"] = json!("CANCELED");
        v["p"] = json!("49000");
        let o = parse_execution_report(&report(v), &FEES).unwrap();
        assert_eq!(o.order_status, OrderStatus::Canceled);
        assert_eq!(o.price, Decimal::from(49000));
    }

    #[test]
    fn zero_algo_order_id_is_a_regular_order() {
        let o = parse_execution_report(&report(with("si", json!(0))), &FEES).unwrap();
        assert_eq!(o.id, "123");
    }

    #[test]
    fn real_limit_fill_from_private_stream_parses() {
        // Captured from the /private stream (fields trimmed to the ones the app reads).
        let v = json!({"s":"BTCUSDT","S":"SELL","o":"LIMIT","q":"0.002","p":"48297.1","ap":"48297.1","sp":"0","x":"TRADE","X":"FILLED","i":1231142866142u64,"z":"0.002","T":1797138053211u64,"si":0,"ss":0});
        let o = parse_execution_report(&report(v), &FEES).unwrap();
        assert_eq!(o.id, "1231142866142");
        assert_eq!(o.order_status, OrderStatus::Filled);
        assert_eq!(o.average_price, Decimal::from_str("48297.1").unwrap());
    }

    #[test]
    fn algo_order_id_is_prefixed() {
        let o = parse_execution_report(&report(with("si", json!(55))), &FEES).unwrap();
        assert_eq!(o.id, "algo-55");
    }

    #[test]
    fn commission_uses_configured_taker_fee() {
        let mut v = base();
        v["z"] = json!("2");
        v["ap"] = json!("100");
        let fees = Fees {
            maker: Decimal::from_str("0.0002").unwrap(),
            taker: Decimal::from_str("0.001").unwrap(),
        };
        let o = parse_execution_report(&report(v), &fees).unwrap();
        assert_eq!(o.commission, Decimal::from_str("0.2").unwrap());
    }
}
