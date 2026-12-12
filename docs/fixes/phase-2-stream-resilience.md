# Phase 2: Stream Resilience Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A dropped connection or failed request never stops data for the session. Each stream reconnects on its own, the UI knows when data is offline, and nothing on the UI thread blocks on the network.

**Architecture:** Each stream is wrapped in `run_forever`, which restarts it with exponential backoff, so one stream ending no longer ends the shared `select!`. On disconnect, streams mark their shared state offline. `Trader` learns whether market data is online, and refuses to open positions or evaluate the stop-loss while it is offline. Interval switching becomes asynchronous. Binance Spot and Binance.US Spot are merged first, so every later change is made once.

**Tech Stack:** Rust 2024, tokio, tokio-tungstenite, reqwest.

**Spec:** [00-overview.md](00-overview.md) (F3, F6, F7, F14, F17, F18)

## Global Constraints

- Phase 1 is merged. This plan uses `Trader`, `actions::exit_position` and `PendingTasks`.
- No new crates.
- Backoff starts at 1 s, doubles to a 30 s cap, and resets after a connection has stayed up for 60 s.
- HTTP: 10 s request timeout, 5 s connect timeout.
- The CLI exchange names `binance_spot` and `binance_us_spot` keep working.
- `cargo build` and `cargo test` pass after every task. Commit after every task.

## Review Focus

- **Wi-Fi drops for 2 minutes, then comes back.** All panels resume without a restart, and the status bar shows a warning while offline. Manual check in Task 4.
- **The stop-loss threshold is crossed while the order book is offline.** No action until data is back, then it is evaluated on fresh prices. Pinned in Task 5.
- **Shift+→ pressed rapidly several times.** The UI never freezes, and the history shown matches the interval selected last. Pinned in Task 6.
- **Wrong or revoked API keys.** Market data keeps streaming, one AUTH error is shown, and the auth endpoint isn't hammered. Pinned in Task 4.
- **The exchange answers slowly or never.** Requests fail after 10 s instead of hanging an order thread forever. Task 2.

---

### Task 1: Merge Binance Spot and Binance.US Spot

**Files:**
- Create: `src/exchanges/binance_spot/venue.rs`
- Modify: `src/exchanges/binance_spot.rs`, `binance_spot/client.rs`, `binance_spot/exchange.rs`, `binance_spot/market_stream.rs`
- Modify: `src/exchanges.rs`, `src/exchanges/factory.rs`
- Delete: `src/exchanges/binance_us_spot.rs`, `src/exchanges/binance_us_spot/`

**Interfaces:**
- Produces:

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpotVenue { Global, Us }
impl SpotVenue {
    pub fn name(&self) -> &'static str;     // "Binance Spot" | "Binance.US Spot"
    pub fn rest_url(&self) -> &'static str; // "https://api.binance.com" | "https://api.binance.us"
    pub fn ws_url(&self) -> &'static str;   // "wss://stream.binance.com:9443" | "wss://stream.binance.us:9443"
}
```

- `BinanceClient::new(venue: SpotVenue, symbol, access_key, secret_key)`
- `BinanceSpotExchange::new(venue: SpotVenue, symbol, candles_limit, orders_sender, logs_sender, access_key, secret_key)`
- The factory maps `"binance_spot"` to `Global` and `"binance_us_spot"` to `Us`.
- The `Filter` enum handles both `"NOTIONAL"` and `"MIN_NOTIONAL"`, each with field `minNotional`. This fixes F14.
- Produces: `fn symbol_from_info(slug: &str, info: SymbolInfo) -> Symbol`

- [ ] **Step 1: Write failing tests** in `client.rs`:
  - `parses_notional_filter`: a `SymbolInfo` JSON with `{"filterType":"NOTIONAL","minNotional":"5.00"}` gives `min_notional == 5`.
  - `parses_min_notional_filter`: the same with `"MIN_NOTIONAL"`.
  - `venue_urls`: assert all six strings above.
- [ ] **Step 2:** Run `cargo test binance_spot`. Expected: compile failure.
- [ ] **Step 3:** Implement and delete the US copy.
- [ ] **Step 4:** Run `cargo test` and `cargo build`. Then run `cargo run -- BTCUSDT --exchange binance_spot`. Expected: tests pass, and the window title reads "BTCUSDT - Binance Spot".
- [ ] **Step 5:** Commit: `refactor: merge Binance Spot and Binance.US into one parametrized exchange`

### Task 2: Shared HTTP client with timeouts

**Files:**
- Modify: `src/exchanges/base/client.rs`
- Modify: the three `Client::builder()` sites (futures, spot, gateio clients)

**Interfaces:**
- Produces: `pub fn http_client() -> reqwest::Client`, with `USER_AGENT`, `.timeout(10 s)` and `.connect_timeout(5 s)`.

- [ ] **Step 1:** Implement, and replace every `Client::builder()` call.
- [ ] **Step 2:** Run `grep -rn "Client::builder" src`. Expected: only `src/exchanges/base/client.rs` matches.
- [ ] **Step 3:** Run `cargo build`. Expected: success.
- [ ] **Step 4:** Commit: `fix: add HTTP timeouts to all exchange clients`

### Task 3: `Backoff` and `run_forever`

**Files:**
- Create: `src/utils/retry.rs`
- Modify: `src/utils.rs`

**Interfaces:**
- Produces:

```rust
pub struct Backoff { /* min, max, current */ }
impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Self;
    pub fn next_delay(&mut self) -> Duration; // returns current, then doubles it (capped at max)
    pub fn reset(&mut self);
}
/// Restarts `task` forever. Logs Warning(name, Some(5)) with the error, or "disconnected" on Ok.
pub async fn run_forever<F, Fut>(name: &'static str, logs: &Sender<Log>, task: F)
where F: FnMut() -> Fut, Fut: Future<Output = Result<(), Box<dyn std::error::Error>>>;
```

  Constants: `MIN_BACKOFF = 1 s`, `MAX_BACKOFF = 30 s`, `HEALTHY_AFTER = 60 s`. If the previous run lasted at least `HEALTHY_AFTER`, reset before sleeping.

- [ ] **Step 1: Write failing tests:**
  - `backoff_doubles_and_caps`: the sequence is 1, 2, 4, 8, 16, 30, 30 s.
  - `backoff_reset_starts_over`.
- [ ] **Step 2:** Run `cargo test retry`. Expected: compile failure.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test retry`. Expected: pass.
- [ ] **Step 5:** Commit: `feat: add retry backoff helper for streams`

### Task 4: Streams reconnect independently and mark state offline

**Files:**
- Create: `src/exchanges/base/streams.rs`
- Modify: `src/exchanges/base.rs`
- Modify: `market_stream.rs`, `open_interest_stream.rs` and `exchange.rs` for `binance_usd_futures`, `binance_spot` and `gateio_usd_futures`
- Modify: `src/exchanges/binance_usd_futures/orders_stream.rs`

**Interfaces:**
- Consumes: `run_forever` (Task 3)
- Produces: `pub fn mark_offline(candles: &SharedCandlesState, book: &SharedOrderBookState, flow: &SharedOrderFlowState)`, which sets `online = false` on all three.
- Every market stream calls `mark_offline` when the socket closes, errors or ends, then returns. Each reconnect fetches a fresh depth snapshot, as `start_market_stream` already does on entry.
- Each `select!` branch becomes `run_forever("MARKET" | "OI" | "ORDERS", &logs, || start_x(...))`. Use non-`move` closures that pass `&client_clone` and `.clone()`d `Arc`s.
- The Binance open-interest stream sets `online = false` on an error before returning it.
- Orders stream:
  - On `create_listen_key` failure with `BinanceError::ApiError { .. }` (bad keys), keep today's behaviour: log `Error("AUTH")` once and park forever.
  - On any other error, return `Err` so it is retried.
  - On a failed `connect_async`, return `Err`.

- [ ] **Step 1: Write a failing test** in `streams.rs`: `mark_offline_sets_all_states_offline`. Start with three states that have `online = true`, then assert all three are `false`.
- [ ] **Step 2:** Run `cargo test streams`. Expected: compile failure.
- [ ] **Step 3:** Implement and wire into all three exchanges.
- [ ] **Step 4:** Run `cargo test` and `cargo build`. Expected: pass.
- [ ] **Step 5: Manual check.** Run `cargo run BTCUSDT`, turn networking off for about 60 s, then turn it back on. Expected: an offline warning appears, and all panels resume within about 30 s.
- [ ] **Step 6:** Commit: `fix: reconnect each stream independently instead of stopping all`

### Task 5: Trader refuses to act on offline data

**Files:**
- Modify: `src/trader.rs`
- Modify: `src/main.rs` (bid/ask read, order keys, stop-loss block)

**Interfaces:**
- Produces:
  - `Trader::set_market(&mut self, bid: Option<Decimal>, ask: Option<Decimal>, online: bool)` replaces `set_bid_ask`.
  - `pub fn is_online(&self) -> bool`
  - `pub fn sl_breached(&self) -> bool`: `online && sl_pnl.is_some() && get_pnl() < -sl_pnl.abs()`
- `market_buy`, `market_sell`, `limit`, `stop` and `reverse` return `None` while offline. `flat` works offline, because reduce-only market orders don't depend on our prices.
- `main.rs` reads `order_book.online` along with bid and ask. When an opening key is pressed while `!trader.is_online()`, it logs `Warning("OFFLINE", None)` with "Market data offline, order not sent". The stop-loss block uses `trader.sl_breached()`.

- [ ] **Step 1: Write failing tests** in `trader.rs`:
  - `opening_orders_blocked_when_offline`: `set_market(Some(100), Some(101), false)`. `market_buy()`, `limit(99)` and `reverse()` are all `None`.
  - `flat_allowed_when_offline`
  - `sl_not_breached_when_offline`
  - `sl_breached_when_pnl_below_limit`: `sl_pnl = -1`, long 1 at 100, bid 98, online. Expect `true`.
- [ ] **Step 2:** Run `cargo test trader`. Expected: compile failure.
- [ ] **Step 3:** Implement and update `main.rs`.
- [ ] **Step 4:** Run `cargo test`. Expected: pass.
- [ ] **Step 5:** Commit: `fix: block new orders and stop-loss evaluation on offline data`

### Task 6: Non-blocking interval switching

**Files:**
- Modify: `src/models/candles.rs`
- Modify: `src/exchanges/base/exchange.rs` (doc comment for `set_interval`)
- Modify: `exchange.rs` for the three exchanges

**Interfaces:**
- Produces: `CandlesState::replace_history(&mut self, interval: Interval, history: Vec<Candle>) -> bool`.
  - Returns `false` and changes nothing if `interval != self.interval`.
  - Otherwise it keeps the current last candle (`live`), rebuilds the buffer from `history`, and pushes `live` again if `live.open_time >= history.last().open_time`.
  - It keeps `online` as it was.
- `Exchange::set_interval` contract: return immediately. Implementations:
  1. Synchronously call `buffer.clear(interval)`.
  2. Spawn a thread that fetches the candles. On `Ok`, call `replace_history`. On `Err`, log `Warning("CANDLES", None)`.
- `start()` uses a new private `fn load_history_sync(&self, interval: Interval) -> Result<(), Box<dyn std::error::Error>>` and propagates errors with `?`. There is no `.unwrap()` left on candle fetches.

- [ ] **Step 1: Write failing tests** in `candles.rs`:
  - `replace_history_ignores_stale_interval`: the buffer is at M5. Replacing with M1 returns `false` and leaves the buffer unchanged.
  - `replace_history_keeps_newer_live_candle`: live candle at t=300 s, history ending at t=240 s. The last candle is the live one.
  - `replace_history_preserves_online`
- [ ] **Step 2:** Run `cargo test candles`. Expected: compile failure.
- [ ] **Step 3:** Implement and wire into the three exchanges.
- [ ] **Step 4:** Run `cargo test`. Then manually press Shift+→ ×3 and Shift+← ×3 quickly. Expected: no freeze, and the final interval shows matching history.
- [ ] **Step 5:** Commit: `fix: fetch interval history off the UI thread`

### Task 7: Logging and signing hygiene

**Files:**
- Modify: every file with `println!`/`eprintln!` under `src/` (market streams, the Gate open-interest stream, `src/models/logs.rs:130`)
- Modify: `src/exchanges/binance_usd_futures/exchange.rs` (`keep_listen_key_alive`)
- Modify: `src/exchanges/binance_usd_futures/client.rs` (signed helpers)

**Interfaces:**
- Market streams return their errors (logged by `run_forever`) instead of printing them.
- The Gate open-interest stream takes `logs: &Sender<Log>` and logs `Warning("OI", Some(5))`.
- `LogManager` sound thread: ignore the result (`let _ = sound_clone.play();`). A missing sound is not worth a log line.
- Listen-key refresh: log Info "Refreshed listen key" only on `Ok`, and `Warning("AUTH", Some(5))` with the error on `Err`.
- Signed futures requests add `("recvWindow", "5000")` before the timestamp.

- [ ] **Step 1:** Implement.
- [ ] **Step 2:** Run `grep -rnE "println!|eprintln!" src`. Expected: no matches.
- [ ] **Step 3:** Run `cargo build && cargo test`. Expected: pass.
- [ ] **Step 4:** Commit: `fix: route stream errors through the log manager`
