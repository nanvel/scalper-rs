use super::client::BinanceClient;
use crate::exchanges::base::depth_sequencer::{DepthSequencer, SeqAction, SequenceMode};
use crate::exchanges::base::streams::mark_offline;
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
    symbol: &str,
    dom_limit: usize,
    shared_candles_state: SharedCandlesState,
    shared_dom_state: SharedOrderBookState,
    shared_order_flow_state: SharedOrderFlowState,
) -> anyhow::Result<()> {
    let (market_url, public_url) = stream_urls(symbol);
    let (market_ws, _) = connect_async(market_url).await?;
    let (public_ws, _) = connect_async(public_url).await?;
    let (_market_write, mut market_read) = market_ws.split();
    let (_public_write, mut public_read) = public_ws.split();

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
    let mut sequencer = DepthSequencer::new(SequenceMode::Futures, depth_snapshot.last_update_id);

    // Either socket ending ends the stream, so both reconnect together.
    while let Some(msg) = tokio::select! {
        m = market_read.next() => m,
        m = public_read.next() => m,
    } {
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
                                anyhow::bail!("order book gap");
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

/// Binance serves USD-M futures streams on split endpoints: kline and aggTrade
/// only on `/market`, depth only on `/public`. The legacy `/stream` path now
/// delivers depth alone, so candles and order flow froze there.
fn stream_urls(symbol: &str) -> (String, String) {
    let s = symbol.to_lowercase();
    (
        format!("wss://fstream.binance.com/market/stream?streams={s}@kline_1m/{s}@aggTrade"),
        format!("wss://fstream.binance.com/public/stream?streams={s}@depth@100ms"),
    )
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
    fn stream_urls_use_split_endpoints() {
        let (market, public) = stream_urls("BTCUSDT");
        assert_eq!(
            market,
            "wss://fstream.binance.com/market/stream?streams=btcusdt@kline_1m/btcusdt@aggTrade"
        );
        assert_eq!(
            public,
            "wss://fstream.binance.com/public/stream?streams=btcusdt@depth@100ms"
        );
    }

    #[test]
    fn depth_event_parses_sequence_fields() {
        let e: DepthUpdateEvent =
            serde_json::from_str(r#"{"e":"depthUpdate","E":1,"U":1,"u":2,"pu":0,"b":[],"a":[]}"#)
                .unwrap();
        assert_eq!(e.first_update_id, 1);
        assert_eq!(e.update_id, 2);
        assert_eq!(e.prev_update_id, Some(0));
    }
}
