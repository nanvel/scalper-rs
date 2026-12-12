# Code Review Fixes: Overview

Findings from the 2026-12-12 review of scalper-rs, grouped into five phases. Each phase has its own plan in this folder and leaves the app in a working, releasable state. Do the phases in order: later plans rely on names introduced by earlier ones.

| Phase | Plan | Theme | Findings |
|---|---|---|---|
| 1 | [phase-1-trading-safety.md](phase-1-trading-safety.md) | Orders, position, stop-loss | F1, F2, F4, F5, F12, F13 |
| 2 | [phase-2-stream-resilience.md](phase-2-stream-resilience.md) | Reconnects, timeouts, offline handling | F3, F6, F7, F14, F17, F18 |
| 3 | [phase-3-market-data-correctness.md](phase-3-market-data-correctness.md) | Order book sequencing, rendering | F8, F16 |
| 4 | [phase-4-sizing-and-config.md](phase-4-sizing-and-config.md) | Quantities, lot size, fees, config | F9, F10, F11, F15 (tick/step) |
| 5 | [phase-5-maintenance.md](phase-5-maintenance.md) | Duplication, clippy, CI, docs | F19, dead code, tooling |

## Findings

Critical (can lose money):

- **F1.** The stop-loss and `cleanup_on_shutdown` call `trader.flat()` and discard the returned `NewOrder`, so no flatten order is ever sent (`src/main.rs:269,275,310,316`).
- **F2.** At shutdown, order and cancel threads are detached, and the process exits before they finish (`src/main.rs:309-323`).
- **F3.** All streams run inside one `tokio::select!`. When one stream returns (WebSocket close, an HTTP error in the open-interest poll, a failed orders connect), every stream stops for the rest of the session. The order book stays marked `online` while showing frozen prices (`src/exchanges/*/exchange.rs`, `market_stream.rs`, `open_interest_stream.rs`).
- **F4.** The orders stream panics on unknown order types or sides and on missing fields, which kills all streams (`src/exchanges/binance_usd_futures/orders_stream.rs:99-146`).
- **F5.** A WebSocket update that arrives before the REST response is dropped, so a quickly filled order stays "pending" forever and the position is wrong (`src/models/orders.rs:105-123`).

High:

- **F6.** No HTTP timeouts on any `reqwest::Client`.
- **F7.** `set_interval` does blocking HTTP on the UI thread and calls `.unwrap()` on the result.
- **F8.** No order book sequence or gap checks on Binance. Gate.io drops the update that straddles the snapshot.
- **F9.** Lot size is cached from the first bid and never updated.
- **F10.** `Symbol::tune_quantity` only works when the step is a power of ten, and it rounds the minimum-notional quantity down.

Medium:

- **F11.** Commission rates are hard-coded at 0.02% / 0.05%.
- **F12.** Cancelled orders are stored as `Filled` and play the "filled" sound.
- **F13.** `consume_orders` reads only one message per frame.
- **F14.** Binance Spot parses `MIN_NOTIONAL`/`notional`, but Binance now uses `NOTIONAL`/`minNotional`. About 770 lines are duplicated between spot and US spot.
- **F15.** Code panics instead of returning errors (Stop through `place_order`, STOP_MARKET cancel, `tick_size = 0`).
- **F16.** `price_to_px` falls back to 0 on overflow, so off-screen prices are drawn at the center line.
- **F17.** `println!`/`eprintln!` calls bypass `LogManager`.
- **F18.** No `recvWindow` on signed requests. A failed listen-key refresh is still logged as "Refreshed".
- **F19.** `C` also clears alerts, which the README doesn't mention.

## Out of scope

- **Gate.io order sizing semantics** (contracts vs base quantity, `quanto_multiplier`). Trading isn't supported on Gate.io, so these values are never used to size orders. Revisit when Gate trading is added.
- **One shared tokio runtime across clients.** It would mean fewer threads, but it fixes no bug.
- **Real per-fill commission from the Binance `n`/`N` fields.** Phase 4 makes the fee rates configurable instead. Exact commission needs per-trade accounting, which is a separate feature.
