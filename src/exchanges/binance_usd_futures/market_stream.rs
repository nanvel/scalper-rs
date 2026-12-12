use crate::exchanges::base::depth_sequencer::{DepthSequencer, SeqAction, SequenceMode};
use crate::exchanges::base::streams::mark_offline;
use super::client::BinanceClient;
use crate::models::{
    Candle, CandlesState, Interval, SharedCandlesState, SharedOrderBookState, SharedOrderFlowState,
    Timestamp,
};
use futures_util::stream::StreamExt;
use rust_decimal::Decimal;
use serde::Deserialize;
use std::str::FromStr;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

pub async fn start_market_stream(
    client: &BinanceClient,
    symbol: &String,
    dom_limit: usize,
    shared_candles_state: SharedCandlesState,
    shared_dom_state: SharedOrderBookState,
    shared_order_flow_state: SharedOrderFlowState,
) -> Result<(), Box<dyn std::error::Error>> {
    let ws_url = format!(
        "wss://fstream.binance.com/stream?streams={}@kline_1m/{}@depth@100ms/{}@aggTrade",
        symbol.to_lowercase(),
        symbol.to_lowercase(),
        symbol.to_lowercase(),
    );
    let (ws_stream, _) = connect_async(ws_url).await?;
    let (_write, mut read) = ws_stream.split();

    let mut candles_state_1m = CandlesState::new(60, Interval::M1);
    for c in client
        .get_candles("1m", candles_state_1m.capacity())
        .await?
    {
        candles_state_1m.push(c);
    }

    let depth_snapshot = client.get_depth(dom_limit).await?;
    {
        let bids: Vec<(Decimal, Decimal)> = depth_snapshot
            .bids
            .iter()
            .filter_map(|b| {
                let price = Decimal::from_str(&b[0]).ok()?;
                let qty = Decimal::from_str(&b[1]).ok()?;
                Some((price, qty))
            })
            .collect();
        let asks: Vec<(Decimal, Decimal)> = depth_snapshot
            .asks
            .iter()
            .filter_map(|a| {
                let price = Decimal::from_str(&a[0]).ok()?;
                let qty = Decimal::from_str(&a[1]).ok()?;
                Some((price, qty))
            })
            .collect();

        let mut buffer = shared_dom_state.write().unwrap();
        buffer.init_snapshot(bids, asks);
    }
    let mut sequencer =
        DepthSequencer::new(SequenceMode::Futures, depth_snapshot.last_update_id);

    while let Some(msg) = read.next().await {
        match msg {
            Ok(Message::Text(text)) => {
                if let Some(data) = extract_inner(&text) {
                    if let Ok(event) = serde_json::from_value::<DepthUpdateEvent>(data.clone()) {
                        match sequencer.check(
                            event.first_update_id,
                            event.update_id,
                            event.prev_update_id,
                        ) {
                            SeqAction::Skip => continue,
                            SeqAction::Apply => {}
                            SeqAction::Gap => {
                                mark_offline(
                                    &shared_candles_state,
                                    &shared_dom_state,
                                    &shared_order_flow_state,
                                );
                                return Err("order book gap".into());
                            }
                        }
                        let mut buffer = shared_dom_state.write().unwrap();
                        for b in event.bids.iter() {
                            if let (Ok(price), Ok(qty)) =
                                (Decimal::from_str(&b[0]), Decimal::from_str(&b[1]))
                            {
                                buffer.update_bid(price, qty);
                            }
                        }
                        for a in event.asks.iter() {
                            if let (Ok(price), Ok(qty)) =
                                (Decimal::from_str(&a[0]), Decimal::from_str(&a[1]))
                            {
                                buffer.update_ask(price, qty);
                            }
                        }
                        buffer.updated = Timestamp::from_milliseconds(event.event_time);
                        buffer.online = true;
                    } else if let Ok(event) = serde_json::from_value::<AggTradeEvent>(data.clone())
                    {
                        if let (Ok(price), Ok(qty)) = (
                            Decimal::from_str(&event.price),
                            Decimal::from_str(&event.quantity),
                        ) {
                            let mut buffer = shared_order_flow_state.write().unwrap();
                            // If maker == true, buyer is the market maker -> trade was seller-initiated (sell)
                            if event.maker {
                                buffer.sell(price, qty);
                            } else {
                                buffer.buy(price, qty);
                            }
                            buffer.updated = Timestamp::from_milliseconds(event.event_time);
                            buffer.online = true;
                        }
                    } else if let Ok(event) = serde_json::from_value::<KlineEvent>(data.clone()) {
                        let candle = Candle {
                            open_time: Timestamp::from_milliseconds(event.kline.start_time),
                            open: Decimal::from_str(&event.kline.open).unwrap(),
                            high: Decimal::from_str(&event.kline.high).unwrap(),
                            low: Decimal::from_str(&event.kline.low).unwrap(),
                            close: Decimal::from_str(&event.kline.close).unwrap(),
                            volume: Decimal::from_str(&event.kline.volume).unwrap(),
                        };
                        candles_state_1m.push(candle);

                        let mut buffer = shared_candles_state.write().unwrap();
                        if let Some(candle) = candles_state_1m.to_candle(&buffer.interval) {
                            buffer.push(candle);
                            buffer.updated = Timestamp::from_milliseconds(event.event_time);
                            buffer.online = true;
                        };
                    }
                }
            }
            Ok(Message::Close(_)) => break,
            Err(e) => {
                mark_offline(
                    &shared_candles_state,
                    &shared_dom_state,
                    &shared_order_flow_state,
                );
                return Err(e.into());
            }
            _ => {}
        }
    }

    mark_offline(
        &shared_candles_state,
        &shared_dom_state,
        &shared_order_flow_state,
    );
    Ok(())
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
struct KlineEvent {
    #[serde(rename = "k")]
    kline: KlineData,
    #[serde(rename = "E")]
    event_time: u64,
}

#[derive(Deserialize)]
struct KlineData {
    #[serde(rename = "t")]
    start_time: u64,
    #[serde(rename = "o")]
    open: String,
    #[serde(rename = "h")]
    high: String,
    #[serde(rename = "l")]
    low: String,
    #[serde(rename = "c")]
    close: String,
    #[serde(rename = "v")]
    volume: String,
}

#[derive(Deserialize)]
struct DepthUpdateEvent {
    #[serde(rename = "U")]
    first_update_id: u64,
    #[serde(rename = "u")]
    update_id: u64,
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

    #[test]
    fn depth_event_parses_sequence_fields() {
        let e: DepthUpdateEvent = serde_json::from_str(
            r#"{"e":"depthUpdate","E":1,"U":1,"u":2,"pu":0,"b":[],"a":[]}"#,
        )
        .unwrap();
        assert_eq!(e.first_update_id, 1);
        assert_eq!(e.update_id, 2);
        assert_eq!(e.prev_update_id, Some(0));
    }
}
