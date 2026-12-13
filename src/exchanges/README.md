# Exchanges

An exchange should implement the `src::exchanges::base::Exchange` trait.
Then add a variant to `ExchangeKind` in `src/exchanges/factory.rs` (its snake_case name is the
`--exchange` / config value) and construct it in `ExchangeFactory::create`.

Exchange responsibilities:

- provide basic symbol information (Symbol)
- keep shared state up-to-date
    - candles
    - order book
    - order flow
    - open interest (optional)
- submit orders (optional)
- provide order updates (optional)

## Shared building blocks

`base` (any exchange):

- `runner::StreamRunner` owns the exchange's one tokio runtime. `start()` runs the
  stream futures on it until `stop()`; `handle()` gives clients a `Handle` for their
  blocking `*_sync` wrappers. Create it in the exchange constructor, pass its handle
  to the client, and call `runner.stop()` from `Exchange::stop`.
- `SharedState::new(candles_limit, interval)` (in `models`) builds the empty states.
- `depth_sequencer`, `streams::mark_offline`, `pending::PendingTasks`.

`binance_base` (Binance venues):

- `rest::BinanceRest`: public REST (exchange info, klines, depth) for one host and
  API path prefix. Venue clients wrap it and add their own endpoints
  (signed orders, open interest).
- `market_stream::MarketStream`: depth snapshot, diff-depth sequencing and
  depth / aggTrade / kline handling. A venue's market stream only opens its
  sockets, picks a `SequenceMode` and feeds each message to `on_message`.
- `klines`, `auth`, `errors`.
