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
    let ws_url = format!(
        "{}/stream?streams={}@kline_1m/{}@depth@100ms/{}@aggTrade",
        client.venue().ws_url(),
        symbol.to_lowercase(),
        symbol.to_lowercase(),
        symbol.to_lowercase(),
    );
    let (ws_stream, _) = connect_async(ws_url).await?;
    let (_write, mut read) = ws_stream.split();

    let mut stream = MarketStream::new(
        SequenceMode::Contiguous,
        client
            .rest()
            .get_candles("1m", MarketStream::CANDLES_1M_LIMIT)
            .await?,
        client.rest().get_depth(dom_limit).await?,
        shared_candles_state,
        shared_dom_state,
        shared_order_flow_state,
    );

    while let Some(msg) = read.next().await {
        if !stream.on_message(msg)? {
            break;
        }
    }
    stream.finish()
}
