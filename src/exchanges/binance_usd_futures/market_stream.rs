use super::client::BinanceClient;
use crate::exchanges::base::depth_sequencer::SequenceMode;
use crate::exchanges::binance_base::market_stream::MarketStream;
use crate::models::{SharedCandlesState, SharedOrderBookState, SharedOrderFlowState};
use futures_util::stream::StreamExt;
use tokio_tungstenite::connect_async;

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

    let mut stream = MarketStream::new(
        SequenceMode::Futures,
        client
            .rest()
            .get_candles("1m", MarketStream::CANDLES_1M_LIMIT)
            .await?,
        client.rest().get_depth(dom_limit).await?,
        shared_candles_state,
        shared_dom_state,
        shared_order_flow_state,
    );

    // Either socket ending ends the stream, so both reconnect together.
    while let Some(msg) = tokio::select! {
        m = market_read.next() => m,
        m = public_read.next() => m,
    } {
        if !stream.on_message(msg)? {
            break;
        }
    }
    stream.finish()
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
}
