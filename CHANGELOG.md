# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- `Ctrl + Q` or `Cmd + Q` exits the app instead of `Esc`, which now only closes the help
- `0` cancels all open orders before it flattens the position
- A limit, stop or market order against the position closes all that is left of it, unless that is more than two sizes
  (lot x multiplier); then it closes one size. It no longer flips a position smaller than the order

### Fixed

- Closing a position with a limit, stop or market order no longer leaves a small rest when the price has moved since
  the entry
- `0`, the stop-loss and the shutdown cleanup wait for open orders to be canceled before closing the position, and
  retry once if Binance rejects the close (`-2022 ReduceOnly Order is rejected`)

## [1.3.0] - 2026-12-26

### Added

- Volume alerts: Shift+click in the volume pane sets a level for the current interval; it fires once, when the current
  candle's volume reaches it, leaving a short line on the right until a new one is set. `C` clears them along with
  price alerts
- Vertical crosshair line at the cursor, through the nearest candle and its volume bars

### Changed

- The volume pane grows with the window: 15% of the chart height, from 80 to 240 pixels
- Volume bars are wider and open interest bars thinner
- Volume bars show the taker buy/sell imbalance: a dim bar for the total volume with a solid bar for the imbalance,
  green when taker buys lead and red when taker sells do
- An unknown exchange name (`--exchange` or `exchange` in the config) fails at startup with the list of valid names

### Fixed

- On macOS, the `caffeinate` process that keeps the display awake no longer outlives the app when it is killed or
  crashes

### Removed

- Volume balance widget in the bottom right corner; the order flow panel now uses the full height
- `gateio_usd_futures` exchange; only Binance (USD futures, spot, US spot) is supported. To add another exchange, ask
  a coding agent to implement it (see `src/exchanges/README.md`)

## [1.2.0] - 2026-12-13

### Added

- Cursor line with a price label that previews what a click does: `LIMIT`/`STOP` `BUY`/`SELL` with Ctrl or
  Ctrl+Shift, `ALERT` with Shift
- Recent events (fills, rejections, offline warnings, stop-loss) shown in the window for a few seconds
- `LOCKED` tag on the price axis while Ctrl freezes re-centring
- Order lines tagged with type, side and quantity; stop orders drawn dashed
- Average entry line with unrealised PnL
- `H` toggles a key bindings overlay

### Changed

- Status bar shows the position side (`LONG` / `SHORT` / `FLAT`), pending order count, lot size and multiplier,
  coloured PnL, labelled fee and a `UTC` clock; segments drop out instead of overlapping on narrow windows
- The status box only appears for offline and sticky errors (e.g. stop-loss hit), sized to fit its text;
  `Backspace` dismisses it
- `theme = auto` switches between light and dark at 06:00 / 20:00 local time without a restart
- Softer, bell-like sounds for order fills and price alerts

### Fixed

- Binance order responses without `avgPrice` are accepted
- Binance order updates are received, and fills are never booked at price 0
- `si:0` order updates are no longer treated as algo orders

## [1.1.0] - 2026-12-12

### Fixed

- Stop-loss and `cleanup_on_shutdown` now actually cancel open orders and flatten the position, with a reduce-only
  order; shutdown waits up to 10 s for in-flight order requests
- Fills that arrive before the REST response are no longer lost; cancelled orders are tracked as cancelled
  (no "filled" sound) while their filled part still counts in the position
- Unexpected order messages (unknown types, sides or missing fields) are ignored instead of crashing the app
- Each stream reconnects on its own with backoff; a dropped connection no longer stops all data for the session
- New orders and the stop-loss are blocked while market data is offline
- HTTP requests time out (10 s) instead of hanging; interval switching no longer blocks the UI
- Order book gaps are detected on Binance and Gate.io, and the book resyncs from a fresh snapshot
- Prices far from the current price are drawn off-screen instead of on the center line
- Order quantities are exact multiples of the step size and meet the minimum notional; the lot size follows the
  current price
- Binance Spot reads the `NOTIONAL` filter; signed futures requests send `recvWindow`

### Added

- `maker_fee` / `taker_fee` config options and config validation at startup
- CI: `cargo fmt --check`, `cargo clippy` and `cargo test`

### Changed

- Binance Spot and Binance.US Spot share one implementation
- Stream errors are reported through the status bar instead of stdout

## [1.0.0] - 2026-01-03

### Added

- Binance.US Spot exchange
- Documentation for exchanges
- `Exchange::cancel_order` now receive `Order` as argument
- Use new
  Binance [Algo API](https://developers.binance.com/docs/derivatives/usds-margined-futures/trade/rest-api/New-Algo-Order)
  for stop orders
- Listen key refresh for Binance Futures
- Config folder changed `$HOME/.scalper/config` -> `$HOME/.scalper-rs/config`

## [0.1.0] - 2025-09-25
