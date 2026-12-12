# Phase 3: Market Data Correctness Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The order book never drifts out of sync with the exchange, and prices outside the visible range are never drawn at the center line.

**Architecture:** A pure `DepthSequencer` decides whether each diff-depth event should be skipped, applied, or treated as a gap. On a gap, the market stream returns an error, and Phase 2's `run_forever` reconnects with a fresh snapshot, so resync needs no extra code. Price-to-pixel conversion becomes a pure, saturating function.

**Tech Stack:** Rust 2024, serde, rust_decimal.

**Spec:** [00-overview.md](00-overview.md) (F8, F16)

## Global Constraints

- Phase 2 is merged. A market stream that returns `Err` is restarted by `run_forever` and fetches a new snapshot.
- Binance USD-M futures rules: drop events with `u < lastUpdateId`. The first applied event must have `U <= lastUpdateId <= u`. Each later event must have `pu == previous u`.
- Binance spot and Gate.io futures rules: drop events with `u <= id`. The first applied event must have `U <= id + 1 <= u`. Each later event must have `U == previous u + 1`.
- No new crates. `cargo build` and `cargo test` pass after every task. Commit after every task.

## Review Focus

- **One WebSocket message lost on a busy symbol.** The book resyncs within one reconnect, and no stale level stays above the ask. Pinned in Task 1 (`Gap`), wired in Tasks 2 and 3.
- **Gate.io's first update straddles the snapshot id.** It must be applied, not dropped. Pinned in Task 1 (contiguous first-event case).
- **A resync storm on a broken feed.** Backoff from Phase 2 limits the snapshot requests, so no extra code is needed. Verify by reading the code in Task 2.
- **An order or alert far from the current price** (e.g. 50% away at the closest zoom). It must be off-screen, never on the center line. Pinned in Task 4.
- **An empty update** (no bids or asks) that still advances `u`. It must count for sequencing. Covered by Task 1, because the sequencer only looks at the ids.

---

### Task 1: `DepthSequencer`

**Files:**
- Create: `src/exchanges/base/depth_sequencer.rs`
- Modify: `src/exchanges/base.rs`

**Interfaces:**
- Produces:

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SequenceMode { Futures, Contiguous }
#[derive(Debug, PartialEq)]
pub enum SeqAction { Skip, Apply, Gap }
pub struct DepthSequencer { /* mode, snapshot_id, last_u: Option<u64> */ }
impl DepthSequencer {
    pub fn new(mode: SequenceMode, snapshot_id: u64) -> Self;
    /// first_u = U, last_u = u, prev_u = pu (Binance futures only)
    pub fn check(&mut self, first_u: u64, last_u: u64, prev_u: Option<u64>) -> SeqAction;
}
```

  The rules are the ones in Global Constraints. `last_u` is recorded only when the result is `Apply`.

- [ ] **Step 1: Write failing tests.** Use snapshot id 100 throughout.
  - `futures_skips_old_events`: `(90, 99, Some(89))` gives `Skip`.
  - `futures_applies_straddling_then_chained`: `(95, 105, Some(94))` gives `Apply`, then `(106, 110, Some(105))` gives `Apply`.
  - `futures_detects_gap`: after the two above, `(111, 115, Some(109))` gives `Gap`.
  - `futures_first_event_after_snapshot_is_gap`: a fresh sequencer, `(101, 105, Some(100))` gives `Gap`.
  - `contiguous_skips_old_events`: `(90, 100, None)` gives `Skip`.
  - `contiguous_applies_straddling_then_chained`: `(95, 105, None)` gives `Apply`, then `(106, 110, None)` gives `Apply`.
  - `contiguous_detects_gap`: then `(112, 115, None)` gives `Gap`.
  - `contiguous_first_event_after_snapshot_is_gap`: a fresh sequencer, `(102, 105, None)` gives `Gap`.
- [ ] **Step 2:** Run `cargo test depth_sequencer`. Expected: compile failure.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test depth_sequencer`. Expected: pass.
- [ ] **Step 5:** Commit: `feat: add order book diff sequencer`

### Task 2: Use the sequencer in Binance futures and spot streams

**Files:**
- Modify: `src/exchanges/binance_usd_futures/market_stream.rs`
- Modify: `src/exchanges/binance_spot/market_stream.rs`

**Interfaces:**
- Consumes: `DepthSequencer`, `SequenceMode` (Task 1)
- `DepthUpdateEvent` gains `#[serde(rename = "U")] first_update_id: u64`, plus `#[serde(rename = "pu")] prev_update_id: Option<u64>` in the futures stream only.
- Create the sequencer right after the snapshot: `Futures` for USD-M, `Contiguous` for spot.
- `Skip`: continue. `Apply`: today's update code. `Gap`: call `mark_offline(..)` and return `Err("order book gap".into())`.
- Remove the old `event.update_id <= depth_snapshot.last_update_id` check.

- [ ] **Step 1: Write failing tests:**
  - `depth_event_parses_sequence_fields` in each stream file. The futures JSON has `"U":1,"u":2,"pu":0`. Spot has `"U":1,"u":2`.
- [ ] **Step 2:** Run `cargo test market_stream`. Expected: compile failure (missing fields).
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test`. Then run `cargo run BTCUSDT` for 5 minutes. Expected: tests pass, and no "order book gap" warnings on a stable connection.
- [ ] **Step 5:** Commit: `fix: detect order book gaps on Binance and resync`

### Task 3: Use the sequencer in the Gate.io stream

**Files:**
- Modify: `src/exchanges/gateio_usd_futures/market_stream.rs`

**Interfaces:**
- Consumes: `DepthSequencer` with `SequenceMode::Contiguous` and `snapshot_id = depth_snapshot.id`
- `OrderBookEvent` gains `#[serde(rename = "u")] last_update_id: u64`.
- Replace `event.first_update_id >= depth_snapshot.id` with the sequencer. Handle `Gap` the same way as in Task 2.
- Delete the two misleading "swap bids/asks" comments (lines 69 and 188).

- [ ] **Step 1: Write a failing test:** `order_book_event_parses_sequence_fields`, with Gate JSON `{"t":1,"U":5,"u":9,"b":[],"a":[]}`.
- [ ] **Step 2:** Run `cargo test gateio`. Expected: compile failure.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test`. Then run `cargo run -- BTC_USDT --exchange gateio_usd_futures` for 5 minutes. Expected: tests pass, and the book stays consistent.
- [ ] **Step 5:** Commit: `fix: apply Gate.io order book updates that straddle the snapshot`

### Task 4: Saturating price-to-pixel conversion

**Files:**
- Modify: `src/renderer.rs:105-109`

**Interfaces:**
- Produces: `pub(crate) fn price_to_px_raw(center_px: i32, center_price: Decimal, tick_size: Decimal, px_per_tick: Decimal, price: Decimal) -> i32`. It clamps to `±PX_LIMIT`, where `const PX_LIMIT: i32 = 1_000_000`. When the `Decimal` → `i32` conversion overflows, it saturates by sign instead of returning 0. `Renderer::price_to_px` delegates to it.

- [ ] **Step 1: Write failing tests.** Use center 300, center price 100, tick 0.1, px/tick 1.
  - `price_to_px_normal`: price 99 gives 310.
  - `price_far_below_is_off_screen_down`: price `-1e20`, or any value whose pixel offset overflows `i32`, gives `PX_LIMIT`.
  - `price_far_above_is_off_screen_up`: price `1e20` gives `-PX_LIMIT`.
- [ ] **Step 2:** Run `cargo test renderer`. Expected: compile failure.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test`. Expected: pass.
- [ ] **Step 5:** Commit: `fix: draw far-away prices off-screen instead of at center`
