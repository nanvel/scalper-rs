//! Kline (candle) payloads shared by the Binance spot and USD-M futures APIs.

use super::errors::{BinanceError, Result};
use crate::models::{Candle, Interval, Timestamp};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::Value;

/// A `<symbol>@kline_<interval>` websocket event.
/// Prices and volume deserialize straight into `Decimal`, so a malformed field
/// fails deserialization and the event is skipped instead of panicking.
#[derive(Deserialize)]
pub struct KlineEvent {
    #[serde(rename = "k")]
    pub kline: KlineData,
    #[serde(rename = "E")]
    pub event_time: u64,
}

#[derive(Deserialize)]
pub struct KlineData {
    #[serde(rename = "t")]
    pub start_time: u64,
    #[serde(rename = "o")]
    pub open: Decimal,
    #[serde(rename = "h")]
    pub high: Decimal,
    #[serde(rename = "l")]
    pub low: Decimal,
    #[serde(rename = "c")]
    pub close: Decimal,
    #[serde(rename = "v")]
    pub volume: Decimal,
    #[serde(rename = "V")]
    pub taker_buy_volume: Decimal,
}

impl KlineData {
    pub fn to_candle(&self) -> Candle {
        Candle {
            open_time: Timestamp::from_milliseconds(self.start_time),
            open: self.open,
            high: self.high,
            low: self.low,
            close: self.close,
            volume: self.volume,
            taker_buy_volume: self.taker_buy_volume,
        }
    }
}

/// Parses the rows of a REST `klines` response
/// (`[openTime, "open", "high", "low", "close", "volume", closeTime, "quoteVolume", trades,
/// "takerBuyVolume", ...]`).
/// Any malformed row fails the whole response, so callers never get history with holes.
pub fn parse_kline_rows(rows: &[Value]) -> Result<Vec<Candle>> {
    rows.iter()
        .map(|row| {
            parse_kline_row(row)
                .ok_or_else(|| BinanceError::ParseError(format!("Malformed kline: {row}")))
        })
        .collect()
}

fn parse_kline_row(row: &Value) -> Option<Candle> {
    let decimal = |i: usize| row.get(i)?.as_str()?.parse::<Decimal>().ok();
    Some(Candle {
        open_time: Timestamp::from_milliseconds(row.get(0)?.as_u64()?),
        open: decimal(1)?,
        high: decimal(2)?,
        low: decimal(3)?,
        close: decimal(4)?,
        volume: decimal(5)?,
        taker_buy_volume: decimal(9)?,
    })
}

/// Binance kline interval name.
pub fn interval_str(interval: Interval) -> &'static str {
    match interval {
        Interval::M1 => "1m",
        Interval::M5 => "5m",
        Interval::M15 => "15m",
        Interval::H1 => "1h",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row() -> Value {
        json!([
            1700000000000u64,
            "100.5",
            "110",
            "90",
            "105",
            "12.5",
            1700000059999u64,
            "1300",
            10,
            "6",
            "650",
            "0"
        ])
    }

    #[test]
    fn parses_rest_rows() {
        let candles = parse_kline_rows(&[row()]).unwrap();
        assert_eq!(candles.len(), 1);
        let c = candles[0];
        assert_eq!(c.open_time, Timestamp::from_milliseconds(1700000000000));
        assert_eq!(c.open, Decimal::new(1005, 1));
        assert_eq!(c.high, Decimal::from(110));
        assert_eq!(c.low, Decimal::from(90));
        assert_eq!(c.close, Decimal::from(105));
        assert_eq!(c.volume, Decimal::new(125, 1));
        assert_eq!(c.taker_buy_volume, Decimal::from(6));
    }

    #[test]
    fn malformed_rest_rows_are_errors() {
        let mut bad_price = row();
        bad_price[2] = json!("not a number");
        let mut numeric_price = row();
        numeric_price[1] = json!(100.5);
        let mut bad_time = row();
        bad_time[0] = json!("1700000000000");
        let cases = [
            bad_price,
            numeric_price,
            bad_time,
            json!([1700000000000u64, "1", "2"]),
            json!([]),
            json!({}),
            json!(null),
        ];
        for case in cases {
            let rows = [row(), case.clone()];
            assert!(
                matches!(parse_kline_rows(&rows), Err(BinanceError::ParseError(_))),
                "expected parse error for {case}"
            );
        }
    }

    #[test]
    fn empty_response_is_empty_history() {
        assert!(parse_kline_rows(&[]).unwrap().is_empty());
    }

    fn event(open: Value) -> Value {
        json!({"e":"kline","E":1700000001000u64,"s":"BTCUSDT","k":{"t":1700000000000u64,"T":1700000059999u64,"i":"1m","o":open,"h":"110","l":"90","c":"105","v":"12.5","V":"6","x":false}})
    }

    #[test]
    fn parses_ws_event() {
        let e: KlineEvent = serde_json::from_value(event(json!("100.5"))).unwrap();
        assert_eq!(e.event_time, 1700000001000);
        let c = e.kline.to_candle();
        assert_eq!(c.open_time, Timestamp::from_milliseconds(1700000000000));
        assert_eq!(c.open, Decimal::new(1005, 1));
        assert_eq!(c.volume, Decimal::new(125, 1));
        assert_eq!(c.taker_buy_volume, Decimal::from(6));
    }

    #[test]
    fn malformed_ws_event_fails_to_parse() {
        for open in [json!("abc"), json!(""), json!(null), json!([])] {
            assert!(
                serde_json::from_value::<KlineEvent>(event(open.clone())).is_err(),
                "expected error for open={open}"
            );
        }
        let mut missing = event(json!("1"));
        missing["k"].as_object_mut().unwrap().remove("c");
        assert!(serde_json::from_value::<KlineEvent>(missing).is_err());
    }

    #[test]
    fn interval_names() {
        assert_eq!(interval_str(Interval::M1), "1m");
        assert_eq!(interval_str(Interval::M5), "5m");
        assert_eq!(interval_str(Interval::M15), "15m");
        assert_eq!(interval_str(Interval::H1), "1h");
    }
}
