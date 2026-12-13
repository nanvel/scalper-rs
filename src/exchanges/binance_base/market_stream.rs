//! Market data stream handling shared by Binance spot and USD-M futures:
//! the depth snapshot, diff-depth sequencing, and depth / aggTrade / kline events.
//! Each exchange only opens its own sockets and feeds the messages to `MarketStream`.

use crate::exchanges::base::depth_sequencer::{DepthSequencer, SeqAction, SequenceMode};
use crate::exchanges::base::streams::mark_offline;
use crate::exchanges::binance_base::klines::KlineEvent;
use crate::models::{
    Candle, CandlesState, Interval, SharedCandlesState, SharedOrderBookState, SharedOrderFlowState,
    Timestamp,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use std::str::FromStr;
use tokio_tungstenite::tungstenite::{Error as WsError, protocol::Message};

/// REST order book snapshot (`depth` endpoint).
#[derive(Deserialize)]
pub struct DepthSnapshot {
    #[serde(rename = "lastUpdateId")]
    pub last_update_id: u64,
    pub bids: Vec<[String; 2]>,
    pub asks: Vec<[String; 2]>,
}

/// Applies market stream messages to the shared candles, order book and order flow states.
pub struct MarketStream {
    candles_1m: CandlesState,
    sequencer: DepthSequencer,
    candles: SharedCandlesState,
    book: SharedOrderBookState,
    flow: SharedOrderFlowState,
}

impl MarketStream {
    /// Capacity of the 1m candles buffer the stream aggregates from; load this many on start.
    pub const CANDLES_1M_LIMIT: usize = 60;

    /// Seeds the 1m candles and the order book snapshot.
    pub fn new(
        mode: SequenceMode,
        candles_1m: Vec<Candle>,
        snapshot: DepthSnapshot,
        candles: SharedCandlesState,
        book: SharedOrderBookState,
        flow: SharedOrderFlowState,
    ) -> Self {
        let mut candles_state_1m = CandlesState::new(Self::CANDLES_1M_LIMIT, Interval::M1);
        for c in candles_1m {
            candles_state_1m.push(c);
        }

        book.write()
            .init_snapshot(parse_levels(&snapshot.bids), parse_levels(&snapshot.asks));

        Self {
            candles_1m: candles_state_1m,
            sequencer: DepthSequencer::new(mode, snapshot.last_update_id),
            candles,
            book,
            flow,
        }
    }

    /// Handles one socket message. Returns `Ok(false)` when the socket closed.
    /// On an error or an order book gap, marks the market offline and returns the error.
    pub fn on_message(&mut self, msg: Result<Message, WsError>) -> anyhow::Result<bool> {
        match msg {
            Ok(Message::Text(text)) => self.on_text(&text)?,
            Ok(Message::Close(_)) => return Ok(false),
            Err(e) => {
                self.mark_offline();
                return Err(e.into());
            }
            _ => {}
        }
        Ok(true)
    }

    /// Marks the market offline after the socket ended.
    pub fn finish(self) -> anyhow::Result<()> {
        self.mark_offline();
        Ok(())
    }

    fn mark_offline(&self) {
        mark_offline(&self.candles, &self.book, &self.flow);
    }

    /// Handles one text frame (raw event or combined-stream `{"stream", "data"}` wrapper).
    pub fn on_text(&mut self, text: &str) -> anyhow::Result<()> {
        let Some(data) = extract_inner(text) else {
            return Ok(());
        };
        if let Ok(event) = serde_json::from_value::<DepthUpdateEvent>(data.clone()) {
            match self
                .sequencer
                .check(event.first_update_id, event.update_id, event.prev_update_id)
            {
                SeqAction::Skip => return Ok(()),
                SeqAction::Apply => {}
                SeqAction::Gap => {
                    self.mark_offline();
                    anyhow::bail!("order book gap");
                }
            }
            let mut buffer = self.book.write();
            for b in event.bids.iter() {
                if let (Ok(price), Ok(qty)) = (Decimal::from_str(&b[0]), Decimal::from_str(&b[1])) {
                    buffer.update_bid(price, qty);
                }
            }
            for a in event.asks.iter() {
                if let (Ok(price), Ok(qty)) = (Decimal::from_str(&a[0]), Decimal::from_str(&a[1])) {
                    buffer.update_ask(price, qty);
                }
            }
            buffer.updated = Timestamp::from_milliseconds(event.event_time);
            buffer.online = true;
        } else if let Ok(event) = serde_json::from_value::<AggTradeEvent>(data.clone()) {
            if let (Ok(price), Ok(qty)) = (
                Decimal::from_str(&event.price),
                Decimal::from_str(&event.quantity),
            ) {
                let mut buffer = self.flow.write();
                // If maker == true, buyer is the market maker -> trade was seller-initiated (sell)
                if event.maker {
                    buffer.sell(price, qty);
                } else {
                    buffer.buy(price, qty);
                }
                buffer.updated = Timestamp::from_milliseconds(event.event_time);
                buffer.online = true;
            }
        } else if let Ok(event) = serde_json::from_value::<KlineEvent>(data) {
            self.candles_1m.push(event.kline.to_candle());

            let mut buffer = self.candles.write();
            if let Some(candle) = self.candles_1m.to_candle(&buffer.interval) {
                buffer.push(candle);
                buffer.updated = Timestamp::from_milliseconds(event.event_time);
                buffer.online = true;
            };
        }
        Ok(())
    }
}

/// Parses `[price, qty]` levels, skipping malformed ones.
fn parse_levels(levels: &[[String; 2]]) -> Vec<(Decimal, Decimal)> {
    levels
        .iter()
        .filter_map(|l| {
            let price = Decimal::from_str(&l[0]).ok()?;
            let qty = Decimal::from_str(&l[1]).ok()?;
            Some((price, qty))
        })
        .collect()
}

fn extract_inner(text: &str) -> Option<serde_json::Value> {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(v) => {
            if v.get("stream").is_some() {
                v.get("data").cloned()
            } else {
                Some(v)
            }
        }
        Err(_) => None,
    }
}

#[derive(Deserialize)]
struct DepthUpdateEvent {
    #[serde(rename = "U")]
    first_update_id: u64,
    #[serde(rename = "u")]
    update_id: u64,
    /// Previous event's `u`; sent by futures only.
    #[serde(rename = "pu")]
    prev_update_id: Option<u64>,
    #[serde(rename = "b")]
    bids: Vec<[String; 2]>,
    #[serde(rename = "a")]
    asks: Vec<[String; 2]>,
    #[serde(rename = "E")]
    event_time: u64,
}

#[derive(Deserialize)]
struct AggTradeEvent {
    #[serde(rename = "p")]
    price: String,
    #[serde(rename = "q")]
    quantity: String,
    #[serde(rename = "m")]
    maker: bool,
    #[serde(rename = "E")]
    event_time: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{OrderBookState, OrderFlowState};
    use parking_lot::RwLock;
    use std::sync::Arc;

    #[test]
    fn spot_depth_event_parses_sequence_fields() {
        let e: DepthUpdateEvent =
            serde_json::from_str(r#"{"e":"depthUpdate","E":1,"U":1,"u":2,"b":[],"a":[]}"#).unwrap();
        assert_eq!(e.first_update_id, 1);
        assert_eq!(e.update_id, 2);
        assert_eq!(e.prev_update_id, None);
    }

    #[test]
    fn futures_depth_event_parses_sequence_fields() {
        let e: DepthUpdateEvent =
            serde_json::from_str(r#"{"e":"depthUpdate","E":1,"U":1,"u":2,"pu":0,"b":[],"a":[]}"#)
                .unwrap();
        assert_eq!(e.first_update_id, 1);
        assert_eq!(e.update_id, 2);
        assert_eq!(e.prev_update_id, Some(0));
    }

    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    fn stream(mode: SequenceMode) -> MarketStream {
        let snapshot: DepthSnapshot = serde_json::from_str(
            r#"{"lastUpdateId":100,"bids":[["99.0","1.0"],["98.0","2.0"]],"asks":[["101.0","1.5"],["bad","1"]]}"#,
        )
        .unwrap();
        MarketStream::new(
            mode,
            vec![],
            snapshot,
            Arc::new(RwLock::new(CandlesState::new(10, Interval::M1))),
            Arc::new(RwLock::new(OrderBookState::new())),
            Arc::new(RwLock::new(OrderFlowState::new())),
        )
    }

    // Recorded from wss://fstream.binance.com combined streams (ids and sizes trimmed).
    const FUTURES_DEPTH: &str = r#"{"stream":"btcusdt@depth@100ms","data":{"e":"depthUpdate","E":1700000000123,"T":1700000000120,"s":"BTCUSDT","U":95,"u":105,"pu":94,"b":[["99.0","0.000"],["97.5","3.0"]],"a":[["101.0","0.5"]]}}"#;
    const FUTURES_AGG_TRADE_SELL: &str = r#"{"stream":"btcusdt@aggTrade","data":{"e":"aggTrade","E":1700000000200,"a":5933014,"s":"BTCUSDT","p":"100.5","q":"0.25","f":100,"l":105,"T":1700000000199,"m":true}}"#;
    const FUTURES_AGG_TRADE_BUY: &str = r#"{"stream":"btcusdt@aggTrade","data":{"e":"aggTrade","E":1700000000300,"a":5933015,"s":"BTCUSDT","p":"100.5","q":"0.75","f":106,"l":106,"T":1700000000299,"m":false}}"#;
    const FUTURES_KLINE: &str = r#"{"stream":"btcusdt@kline_1m","data":{"e":"kline","E":1700000000400,"s":"BTCUSDT","k":{"t":1699999980000,"T":1700000039999,"s":"BTCUSDT","i":"1m","f":100,"L":200,"o":"100.0","c":"100.5","h":"101.0","l":"99.5","v":"12.5","n":100,"x":false,"q":"1250.0","V":"6.0","Q":"600.0","B":"0"}}}"#;
    // Spot combined stream depth event (no `pu`).
    const SPOT_DEPTH: &str = r#"{"stream":"btcusdt@depth@100ms","data":{"e":"depthUpdate","E":1700000000500,"s":"BTCUSDT","U":95,"u":105,"b":[["98.0","5.0"]],"a":[]}}"#;

    #[test]
    fn snapshot_seeds_order_book() {
        let s = stream(SequenceMode::Futures);
        let book = s.book.read();
        assert_eq!(book.bid(), Some(d("99.0")));
        assert_eq!(book.ask(), Some(d("101.0")));
        assert_eq!(book.asks.len(), 1, "malformed level is skipped");
    }

    #[test]
    fn handles_recorded_futures_events() {
        let mut s = stream(SequenceMode::Futures);
        for msg in [
            FUTURES_DEPTH,
            FUTURES_AGG_TRADE_SELL,
            FUTURES_AGG_TRADE_BUY,
            FUTURES_KLINE,
        ] {
            assert!(
                s.on_message(Ok(Message::Text(msg.into()))).unwrap(),
                "{}",
                msg
            );
        }

        let book = s.book.read();
        assert_eq!(book.bid(), Some(d("98.0")), "zero qty removes the level");
        assert_eq!(book.bids.get(&d("97.5")), Some(&d("3.0")));
        assert_eq!(book.asks.get(&d("101.0")), Some(&d("0.5")));
        assert_eq!(book.updated, Timestamp::from_milliseconds(1700000000123));
        assert!(book.online);

        let flow = s.flow.read();
        assert_eq!(flow.sells.get(&d("100.5")), Some(&d("0.25")));
        assert_eq!(flow.buys.get(&d("100.5")), Some(&d("0.75")));
        assert_eq!(flow.updated, Timestamp::from_milliseconds(1700000000300));
        assert!(flow.online);

        let candles = s.candles.read();
        let last = candles.last().unwrap();
        assert_eq!(last.open_time, Timestamp::from_milliseconds(1699999980000));
        assert_eq!(last.close, d("100.5"));
        assert_eq!(candles.updated, Timestamp::from_milliseconds(1700000000400));
        assert!(candles.online);
    }

    #[test]
    fn handles_recorded_spot_depth_event() {
        let mut s = stream(SequenceMode::Contiguous);
        s.on_text(SPOT_DEPTH).unwrap();
        let book = s.book.read();
        assert_eq!(book.bids.get(&d("98.0")), Some(&d("5.0")));
        assert!(book.online);
    }

    #[test]
    fn gap_marks_offline_and_fails() {
        let mut s = stream(SequenceMode::Futures);
        s.on_text(FUTURES_AGG_TRADE_BUY).unwrap();
        s.on_text(FUTURES_DEPTH).unwrap();
        let gap = FUTURES_DEPTH.replace(r#""U":95,"u":105,"pu":94"#, r#""U":110,"u":120,"pu":109"#);
        assert!(s.on_text(&gap).is_err());
        assert!(!s.book.read().online);
        assert!(!s.flow.read().online);
        assert!(!s.candles.read().online);
    }

    #[test]
    fn close_and_unknown_messages() {
        let mut s = stream(SequenceMode::Futures);
        assert!(!s.on_message(Ok(Message::Close(None))).unwrap());
        assert!(s.on_message(Ok(Message::Text("not json".into()))).unwrap());
        assert!(
            s.on_message(Ok(Message::Text(r#"{"result":null,"id":1}"#.into())))
                .unwrap()
        );
        assert!(s.on_message(Err(WsError::ConnectionClosed)).is_err());
        assert!(!s.book.read().online);
    }
}
