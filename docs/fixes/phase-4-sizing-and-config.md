# Phase 4: Sizing and Config Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every order quantity is valid for the exchange, lot size follows the current price, bad symbol or config values are rejected at startup, and fee rates are configurable.

**Architecture:** `Symbol::tune_quantity` rounds to multiples of the step size and rounds the minimum notional up. A new `Symbol::validate` is called by every exchange's `start()`. `Trader` computes the lot from the current bid on every call. `Config` gains `maker_fee` and `taker_fee`, plus a `validate()` step, and the fees reach the futures client through a `Fees` value.

**Tech Stack:** Rust 2024, rust_decimal, serde/toml.

**Spec:** [00-overview.md](00-overview.md) (F9, F10, F11, F15 for tick/step)

## Global Constraints

- Phases 1–3 are merged. This plan changes `parse_execution_report` from Phase 1 Task 3.
- Default fees: `maker_fee = 0.0002`, `taker_fee = 0.0005`. Both must satisfy 0 ≤ fee < 0.01.
- `lot_size > 0` and every `lot_mult_* >= 1`.
- No new crates. `cargo build` and `cargo test` pass after every task. Commit after every task.

## Review Focus

- **A symbol with a non-power-of-ten step** (0.5, 5, 10). Every quantity sent must be an exact multiple of the step. Pinned in Task 1.
- **A cheap lot where the minimum notional decides the size.** The quantity must meet the minimum after rounding. Pinned in Task 1.
- **The price doubles during a session.** A lot keeps roughly `lot_size` worth of quote currency. Pinned in Task 2.
- **A config typo such as `lot_mult_2 = 0`.** The app exits at startup with a clear message instead of sending zero-size orders. Pinned in Task 3.
- **An exchange returning a symbol without PRICE_FILTER or LOT_SIZE.** Startup error, not a later division-by-zero panic. Pinned in Task 1.

---

### Task 1: Correct quantity rounding and symbol validation

**Files:**
- Modify: `src/models/symbol.rs`
- Modify: `start()` in `src/exchanges/binance_usd_futures/exchange.rs`, `binance_spot/exchange.rs` and `gateio_usd_futures/exchange.rs`

**Interfaces:**
- Produces: `pub fn tune_quantity(&self, quantity: Decimal, price: Decimal) -> Decimal`, which keeps its signature. Algorithm:
  1. `q = max(floor(quantity / step) * step, step)`
  2. If `q * price < min_notional`, return `ceil(min_notional / price / step) * step`.
  3. Otherwise return `q`.
- Produces: `pub fn validate(&self) -> Result<(), String>`. It fails if `tick_size <= 0` or `step_size <= 0`, with a message naming the symbol and field. `start()` calls `symbol.validate()?` right after fetching the symbol.

- [ ] **Step 1: Write failing tests** in `symbol.rs`, using `sym(tick, step, min_notional)`:
  - `rounds_down_to_decimal_step`: step 0.001, qty 0.0023456, price 50000 gives 0.002.
  - `rounds_down_to_half_step`: step 0.5, qty 1.7, price 10, min notional 0 gives 1.5.
  - `rounds_down_to_integer_step`: step 5, qty 23, price 1, min notional 0 gives 20.
  - `min_notional_rounds_up`: step 0.001, min notional 5, price 3000, qty 0.001 gives 0.002.
  - `tiny_quantity_becomes_one_step`: step 0.001, qty 0.0000001, price 1, min notional 0 gives 0.001.
  - `validate_rejects_zero_tick` and `validate_rejects_zero_step`.
- [ ] **Step 2:** Run `cargo test symbol`. Expected: compile failure (no `validate`). With the validate tests commented out, the half-step, integer-step and min-notional tests fail.
- [ ] **Step 3:** Implement and call `validate` from the three `start()` methods.
- [ ] **Step 4:** Run `cargo test`. Expected: pass.
- [ ] **Step 5:** Commit: `fix: round order quantities to step multiples and validate symbols`

### Task 2: Lot size follows the current price

**Files:**
- Modify: `src/trader.rs` (remove the `size_base` field)

**Interfaces:**
- Produces: `fn single_size(&self) -> Option<Decimal>`, which is `symbol.tune_quantity(size_quote / bid, bid)` computed from the current bid on every call. It replaces `get_single_size(&mut self)`. The order methods may now take `&self`.
- `get_lots(&self) -> f64` divides by `single_size()`, and returns `0.0` when there is no bid.

- [ ] **Step 1: Write failing tests:**
  - `lot_size_follows_price`: `size_quote = 100`, step 0.001. Bid 100 gives `market_buy().quantity == 1`. After `set_market(Some(200), Some(201), true)` it gives `0.5`.
  - `get_lots_uses_current_price`: long 1 at bid 100 gives 1. At bid 200 it gives 2.
- [ ] **Step 2:** Run `cargo test trader`. Expected: `lot_size_follows_price` fails (stays at 1).
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test`. Expected: pass.
- [ ] **Step 5:** Commit: `fix: recompute lot size from the current price`

### Task 3: Config validation and configurable fees

**Files:**
- Modify: `src/models/config.rs`
- Modify: `src/main.rs` (call `validate` after `load`)
- Modify: `src/exchanges/factory.rs`
- Modify: `src/exchanges/binance_usd_futures/client.rs` (`Fees`, `BinanceOrder::commission`)
- Modify: `src/exchanges/binance_usd_futures/orders_stream.rs` (`parse_execution_report`)
- Modify: `README.md` (config example)

**Interfaces:**
- Produces in `config.rs`: the fields `maker_fee: Decimal` and `taker_fee: Decimal`, with serde defaults from Global Constraints, and `pub fn validate(&self) -> Result<(), String>`. `main.rs` logs the error and exits with status 1, the same way as a config load error.
- Produces in `client.rs`:

```rust
#[derive(Clone, Copy, Debug)]
pub struct Fees { pub maker: Decimal, pub taker: Decimal }
impl Fees { pub fn rate(&self, order_type: &str) -> Decimal; } // "LIMIT" -> maker, else taker
```

  `BinanceClient::new(symbol, access_key, secret_key, fees: Fees)` stores the fees. `BinanceOrder::commission(&self, fees: &Fees)` uses them.
- Changes `parse_execution_report(er: &ExecutionReport, fees: &Fees) -> Option<Order>`.
- `BinanceUSDFuturesExchange::new` gains `fees: Fees`. The factory builds it from `config.maker_fee` and `config.taker_fee`.

- [ ] **Step 1: Write failing tests:**
  - In `config.rs`, parse with `toml::from_str::<Config>`:
    - `fees_default_when_missing`: `""` gives maker 0.0002 and taker 0.0005.
    - `validate_rejects_zero_multiplier`: `lot_mult_2 = 0` fails validation.
    - `validate_rejects_non_positive_lot_size`: `lot_size = 0`.
    - `validate_rejects_huge_fee`: `taker_fee = 0.5`.
    - `validate_accepts_defaults`.
  - In `orders_stream.rs`, `commission_uses_configured_taker_fee`: a filled MARKET with `z` = 2 and `ap` = 100, and fees taker 0.001, gives commission 0.2.
- [ ] **Step 2:** Run `cargo test config orders_stream`. Expected: compile failure.
- [ ] **Step 3:** Implement, update callers, and add `maker_fee` / `taker_fee` to the README config example.
- [ ] **Step 4:** Run `cargo test` and `cargo build`. Expected: pass.
- [ ] **Step 5:** Commit: `feat: validate config and make fee rates configurable`
