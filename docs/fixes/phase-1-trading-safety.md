# Phase 1: Trading Safety Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The tracked position always matches the exchange. The stop-loss and shutdown cleanup actually flatten. Unexpected exchange messages never crash the app.

**Architecture:** Add an `OrderStatus::Canceled` state and make `Orders::consume` tolerant of out-of-order REST and WebSocket messages by buffering updates for orders it doesn't know yet. Parse orders-stream messages into `Option<Order>`, never panicking. Move "exit the position" into a testable `actions` module that both the stop-loss and shutdown use. Track order/cancel threads so `stop()` can wait for them. Flatten orders are sent with `reduceOnly`.

**Tech Stack:** Rust 2024, rust_decimal, serde_json, std threads and mpsc. Binance USD-M Futures REST and WebSocket.

**Spec:** [00-overview.md](00-overview.md) (F1, F2, F4, F5, F12, F13, plus F15 for the futures client)

## Global Constraints

- No new crates.
- `cargo build` and `cargo test` pass after every task. Touched code adds no new clippy warnings.
- Only `binance_usd_futures` trades. Other exchanges only need to keep compiling, e.g. with the new `NewOrder` field.
- Commit after every task.

## Review Focus

- **Pressing `0` twice quickly, or the stop-loss firing while a manual flatten is in flight.** This must never reverse the position. Pinned by `reduceOnly` (Task 4).
- **A limit order filled before its REST response arrives** (Ctrl+click at the bid). The position must count the fill. Pinned in Task 2.
- **An order placed outside the app on the same symbol**, including types like TAKE_PROFIT_MARKET. It must be ignored, not crash anything. Pinned in Task 3.
- **Closing the window while cancels are in flight.** The cancels must reach the exchange before exit, or time out with a logged warning. Pinned in Task 5.
- **A partly filled order that is then cancelled.** Its filled part must stay in the position and PnL, and it must not play the "filled" sound. Pinned in Task 1.

---

### Task 1: `OrderStatus::Canceled` and shared status mapping

**Files:**
- Modify: `src/models/orders.rs` (enum, `consume`, `last_closed`)
- Modify: `src/exchanges/binance_usd_futures/client.rs` (`get_order`, `place_order`, `cancel_order`, `cancel_stop_order`)
- Modify: `src/exchanges/binance_usd_futures/orders_stream.rs:109-113`

**Interfaces:**
- Produces: `OrderStatus::{Pending, Filled, Canceled}`
- Produces: `pub fn parse_order_status(s: &str) -> OrderStatus` in `client.rs`. `"NEW"` and `"PARTIALLY_FILLED"` map to Pending, `"FILLED"` to Filled, anything else (CANCELED, EXPIRED, REJECTED, EXPIRED_IN_MATCH) to Canceled.
- Produces: `Orders::consume` returns `true` only when the stored order became `Filled`.

- [ ] **Step 1: Write failing tests.** Add a test helper to `orders.rs`, used by Tasks 2 and 4 as well:

```rust
fn order(id: &str, side: OrderSide, status: OrderStatus, exec: &str, is_update: bool) -> Order
// qty = 1, price = avg = 100, commission = 0, timestamp = Timestamp::from_seconds(0)
fn dec(s: &str) -> Decimal // Decimal::from_str(s).unwrap()

#[test] fn consume_canceled_order_is_not_reported_as_filled() {
    let mut o = Orders::new();
    assert!(!o.consume(order("1", OrderSide::Buy, OrderStatus::Pending, "0", false)));
    assert!(!o.consume(order("1", OrderSide::Buy, OrderStatus::Canceled, "0", true)));
    assert!(o.open().is_empty());
}
#[test] fn canceled_partial_fill_counts_in_balance() {
    let mut o = Orders::new();
    o.consume(order("1", OrderSide::Buy, OrderStatus::Pending, "0", false));
    o.consume(order("1", OrderSide::Buy, OrderStatus::Canceled, "0.4", true));
    assert_eq!(o.base_balance(), dec("0.4"));
    assert_eq!(o.last_closed().unwrap().id, "1");
}
```

Add tests to `client.rs` asserting `parse_order_status` for `"NEW"`, `"PARTIALLY_FILLED"`, `"FILLED"`, `"CANCELED"`, `"EXPIRED"` and `"REJECTED"`.

- [ ] **Step 2:** Run `cargo test orders client`. Expected: compile failure (no `Canceled`, no `parse_order_status`).
- [ ] **Step 3: Implement.**
  - `last_closed` keeps orders where `order_status != Pending && executed_quantity > 0`.
  - Every status match in `client.rs` and `orders_stream.rs` uses `parse_order_status`.
  - `cancel_order` maps `resp.status` instead of forcing Filled.
  - `cancel_stop_order` returns `Canceled`.
  - In `orders_stream.rs`, the `price` match treats Canceled like Pending (its order price, not `ap`).
- [ ] **Step 4:** Run `cargo test`. Expected: all pass.
- [ ] **Step 5:** Commit: `fix: track canceled orders separately from filled`

### Task 2: `Orders::consume` tolerates out-of-order messages

**Files:**
- Modify: `src/models/orders.rs`

**Interfaces:**
- Consumes: `OrderStatus::Canceled` (Task 1)
- Produces: the same `pub fn consume(&mut self, order: Order) -> bool`, with these rules:
  1. **Known id, stored order Pending:** replace it if `supersedes(&new, &stored)`. Return `true` if it was replaced and the new status is `Filled`.
  2. **Known id, stored order terminal** (Filled or Canceled): ignore it and return `false`.
  3. **Unknown id, `!is_update`** (a REST response): if an orphan with that id exists, remove it and insert whichever of the two supersedes the other. Return `true` if the inserted order is `Filled`.
  4. **Unknown id, `is_update`:** store or replace it in `orphans` if it supersedes the existing orphan, and return `false`. Orphans never count toward balance or PnL.
- Private: `fn supersedes(new: &Order, old: &Order) -> bool`. True when `old` is Pending and either `new` is not Pending or `new.executed_quantity >= old.executed_quantity`.
- Private: field `orphans: VecDeque<Order>` and `const MAX_ORPHANS: usize = 256`. Drop the oldest orphan when the queue is full.

- [ ] **Step 1: Write failing tests.**

```rust
#[test] fn ws_fill_before_rest_ack_is_not_lost() {
    let mut o = Orders::new();
    assert!(!o.consume(order("7", OrderSide::Buy, OrderStatus::Filled, "1", true)));
    assert!(o.consume(order("7", OrderSide::Buy, OrderStatus::Pending, "0", false)));
    assert_eq!(o.base_balance(), dec("1"));
    assert!(o.open().is_empty());
}
#[test] fn stale_pending_update_does_not_regress_partial_fill() { /* insert Pending exec 0.5, consume Pending exec 0.2 update → base_balance == 0.5 */ }
#[test] fn updates_for_unknown_orders_are_not_counted() { /* only an update consumed → base_balance == 0, open() empty */ }
#[test] fn orphans_are_bounded() { /* 300 updates with distinct ids → o.orphans.len() == 256 */ }
```

- [ ] **Step 2:** Run `cargo test orders`. Expected: the first two tests fail.
- [ ] **Step 3:** Implement the rules above.
- [ ] **Step 4:** Run `cargo test orders`. Expected: pass.
- [ ] **Step 5:** Commit: `fix: keep order fills that arrive before the REST ack`

### Task 3: Panic-free order parsing in the futures client and orders stream

**Files:**
- Modify: `src/exchanges/binance_usd_futures/orders_stream.rs` (replace `process_filled_order`)
- Modify: `src/exchanges/binance_usd_futures/client.rs` (`place_order`, `cancel_order`)

**Interfaces:**
- Produces: `pub fn parse_execution_report(er: &ExecutionReport) -> Option<Order>`. It returns `None` for:
  - an unknown side or type (anything other than MARKET, LIMIT, STOP_MARKET)
  - a missing `S`, `o`, `X`, `q`, `z`, `ap` or `T`
  - `STOP_MARKET` with status `EXPIRED` (the existing skip)

  `is_update` is always `true`. The id is `"algo-{si}"` when `si` is present, otherwise `i`. Commission stays as today: 0.0002 for LIMIT, 0.0005 for everything else. The stream loop sends only `Some` values.
- Produces: `fn order_params(symbol: &str, order: &NewOrder) -> Result<Vec<(&'static str, String)>>` in `client.rs`. It returns `Err(BinanceError::InvalidParameter(..))` for `OrderType::Stop`, or for a limit order without a price. `place_order` uses it.
- `cancel_order` returns `Err(BinanceError::InvalidParameter(..))` for STOP_MARKET instead of panicking.

- [ ] **Step 1: Write failing tests** in `orders_stream.rs`. Build `ExecutionReport` with `serde_json::from_value(json!({...}))`:
  - `parses_filled_market_order`: `"o":"MARKET","X":"FILLED","S":"BUY","q":"0.01","z":"0.01","ap":"50000","i":123,"T":1` gives `Some`, with id `"123"`, `Filled`, `executed_quantity == 0.01`, `average_price == 50000`.
  - `unknown_order_type_is_ignored`: `"o":"TAKE_PROFIT_MARKET"` gives `None`.
  - `unknown_side_is_ignored`: `"S":"X"` gives `None`.
  - `missing_avg_price_is_ignored`: no `"ap"` gives `None`.
  - `canceled_limit_order_maps_to_canceled`: `"o":"LIMIT","X":"CANCELED","p":"49000"` gives status `Canceled` and price `49000`.
  - `algo_order_id_is_prefixed`: `"si":55` gives id `"algo-55"`.

  In `client.rs`:
  - `limit_order_params_include_price_and_gtc`
  - `stop_order_params_are_rejected`
  - `limit_without_price_is_rejected`
- [ ] **Step 2:** Run `cargo test orders_stream client`. Expected: compile failure.
- [ ] **Step 3:** Implement. Remove every `panic!` and every `.unwrap()` on report fields.
- [ ] **Step 4:** Run `cargo test`. Expected: pass.
- [ ] **Step 5:** Commit: `fix: never panic on unexpected order messages`

### Task 4: Reduce-only flatten orders

**Files:**
- Modify: `src/models/orders.rs` (`NewOrder`)
- Modify: `src/trader.rs`
- Modify: `src/exchanges/binance_usd_futures/client.rs` (`order_params`)

**Interfaces:**
- Produces: `NewOrder { order_type, order_side, quantity, price, pub reduce_only: bool }`. `Trader::flat` sets `true`. Every other `Trader` constructor sets `false`.
- `order_params` adds `("reduceOnly", "true")` when `reduce_only` is set.

- [ ] **Step 1: Write failing tests.** In `trader.rs`, add a helper that builds a `Trader` with a `Symbol` (tick 0.1, step 0.001, min notional 5) and consumes filled orders:
  - `flat_long_is_reduce_only_sell`: after a filled buy of 2, `flat()` gives `Market`, `Sell`, quantity 2, `reduce_only == true`.
  - `reverse_is_not_reduce_only`: same setup, `reverse()` gives quantity 4, `reduce_only == false`.

  In `client.rs`: `reduce_only_order_sends_reduce_only_param`.
- [ ] **Step 2:** Run `cargo test trader client`. Expected: compile failure.
- [ ] **Step 3:** Implement. Fix every `NewOrder { .. }` literal in the crate.
- [ ] **Step 4:** Run `cargo test`. Expected: pass.
- [ ] **Step 5:** Commit: `feat: send flatten orders as reduce-only`

### Task 5: Track in-flight order threads, and wait for them in `stop()`

**Files:**
- Create: `src/exchanges/base/pending.rs`
- Modify: `src/exchanges/base.rs` (add `pub mod pending;`)
- Modify: `src/exchanges/binance_usd_futures/exchange.rs`

**Interfaces:**
- Produces:

```rust
#[derive(Clone, Default)]
pub struct PendingTasks { /* Arc<(Mutex<usize>, Condvar)> */ }
impl PendingTasks {
    pub fn spawn<F: FnOnce() + Send + 'static>(&self, f: F);
    /// true if every task finished before the timeout
    pub fn wait(&self, timeout: Duration) -> bool;
}
```

  The counter is decremented by a guard's `Drop`, so a panicking task still counts down.
- `BinanceUSDFuturesExchange` gains `pending: PendingTasks`. `place_order` and `cancel_order` use `self.pending.spawn` instead of `thread::spawn`, and `.ok()` instead of `.unwrap()` on channel sends. `stop()` first calls `self.pending.wait(Duration::from_secs(10))`. On `false`, it logs `LogLevel::Warning("SHUTDOWN", None)` with "Some order requests did not finish", then stops the streams.

- [ ] **Step 1: Write failing tests** in `pending.rs`:
  - `wait_returns_true_after_tasks_finish`: a task sleeps 50 ms and then sets an `AtomicBool`. `wait(1 s)` returns `true` and the flag is set.
  - `wait_times_out`: a task sleeps 500 ms. `wait(50 ms)` returns `false`.
  - `panicking_task_still_counts_down`: a task panics. `wait(1 s)` returns `true`.
- [ ] **Step 2:** Run `cargo test pending`. Expected: compile failure.
- [ ] **Step 3:** Implement and wire into the futures exchange.
- [ ] **Step 4:** Run `cargo test`. Expected: pass.
- [ ] **Step 5:** Commit: `fix: wait for in-flight order requests on shutdown`

### Task 6: `exit_position` and `drain_orders`, wired into main

**Files:**
- Create: `src/actions.rs`
- Modify: `src/main.rs` (`mod actions;`, `consume_orders` closure, stop-loss block at 262-287, shutdown block at 309-317)

**Interfaces:**
- Consumes: `Trader::flat` (reduce-only, from Task 4), `Exchange` trait, `PendingTasks` behaviour of `stop()` (Task 5)
- Produces:

```rust
pub struct Drained { pub any: bool, pub filled: Vec<Order> }
/// Consume every queued order update.
pub fn drain_orders(rx: &Receiver<Order>, trader: &mut Trader) -> Drained;
/// Cancel every open order, then send the reduce-only flatten order if there is a position.
pub fn exit_position(trader: &Trader, exchange: &dyn Exchange);
```

- `main.rs` changes:
  - The order closure becomes `drain_orders`. Log each filled order with `Sound::OrderFilled`, as today.
  - The stop-loss block calls `exit_position(&trader, exchange.as_ref())` once and keeps `sl_triggered`.
  - The shutdown block runs, in order: `drain_orders`, `exit_position`, `exchange.stop()`.
  - Remove the duplicate `trader.flat()` calls.

- [ ] **Step 1: Write failing tests** in `actions.rs`. Use a `RecordingExchange` that implements `Exchange`, with `placed: Mutex<Vec<(OrderType, OrderSide, Decimal, bool)>>` and `canceled: Mutex<Vec<String>>`. The other methods are no-ops, and `start` returns `Err`.
  - `exit_position_cancels_open_orders_and_flattens_long`: filled buy of 2 plus a pending limit `"L1"`. `canceled == ["L1"]`, and `placed == [(Market, Sell, 2, true)]`.
  - `exit_position_without_position_places_nothing`.
  - `drain_orders_consumes_all_queued`: send 3 orders (2 filled). Expect `any == true` and `filled.len() == 2`.
- [ ] **Step 2:** Run `cargo test actions`. Expected: compile failure.
- [ ] **Step 3:** Implement and wire into `main.rs`.
- [ ] **Step 4:** Run `cargo test` and `cargo build`. Expected: pass.
- [ ] **Step 5: Manual check** (needs Binance API keys, on testnet or with the minimum lot). Start with `--sl-pnl 0.01` and open a position. Expect a "Stop-loss triggered" log and the position flat on the exchange.
- [ ] **Step 6:** Commit: `fix: stop-loss and shutdown cleanup actually flatten the position`
