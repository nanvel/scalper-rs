# Scalper

A desktop app for scalping (trading) written in Rust.

![ui 2026-12-26](https://github.com/nanvel/scalper-rs/releases/download/1.3.0/ui_20261226.png)

## Running the app

```shell
git pull git@github.com:nanvel/scalper-rs.git
cd scalper-rs
cargo run BTCUSDT
```

Command line options:

```text
Arguments:
  <SYMBOL>  

Options:
      --exchange <EXCHANGE>  [possible values: binance_usd_futures, binance_spot, binance_us_spot]
      --theme <THEME> (dark, light, auto: light 06:00-20:00 local time, re-checked every minute)       
      --lot-size <LOT_SIZE> (lot size in quote)
      --sl-pnl <SL_PNL> (optional, stop-loss PnL, see below)
```

Stop-loss: when `--sl-pnl` (or `sl_pnl` in the config) is set and the PnL drops below it, the app cancels all open
orders, waits for that, and then sends a reduce-only market order that flattens the position. It fires once per session, and it is
skipped while market data is offline (it is evaluated again on fresh prices once the connection is back).
While market data is offline, orders that open or increase a position are refused; flattening (`0`) still works.

Available exchanges (`--exchange` or `exchange` in the config; see `ExchangeKind` in `src/exchanges/factory.rs`):

- `binance_usd_futures` (default, trading is supported)
- `binance_spot`
- `binance_us_spot` (available for US IPs)

An unknown name stops the app at startup with the list of valid ones.

Need another exchange? Ask a coding agent (e.g. Claude Code) to add it: point it at `src/exchanges/README.md`,
which describes the `Exchange` trait to implement, and use the Binance exchanges as a reference.

Usage (the same list is shown in the app with `H`):

- `+` / `-` - market buy / sell (lot x multiplier): lot size in quote times the chosen multiplier
- `0` (zero) - cancel all orders, flatten the position
- `R` - reverse the position
- `1`, `2`, `3`, `4` - choose lot multiplier
- `Ctrl + LBC (Left Button Click)` - limit order (Ctrl also locks the view)
- `Ctrl + Shift + LBC` - stop order
- `Shift + LBC` - price alert (enable sound in config)
- `Shift + LBC` in the volume pane - volume alert for the current interval (fires once, on the current candle only)
- `C` - cancel all orders, clear alerts
- `Backspace` - dismiss the red status box (stop-loss hit, no fills)
- `Shift + Up/Down` - zoom price out / in
- `Shift + Left/Right` - change interval
- `N` - reset order flow and volume scale (aggressive volume)
- `H` - show / hide this help (an overlay with these key bindings)
- `Esc` - close this help
- `Ctrl + Q` / `Cmd + Q` - exit the app

One size is the lot times the multiplier. An order against the position closes all that is left of it, unless that is
more than two sizes; then it closes one size. Open orders of the same type and side count as already closing their part.

## Configuration

See `src/models/config.rs` for available configuration options.

The config file should be placed in `$HOME/.scalper-rs/config` (toml format).
Invalid values (e.g. `lot_size <= 0`, a `lot_mult_*` below 1, or a fee outside `[0, 0.01)`) stop the app at startup.
`maker_fee` and `taker_fee` (defaults 0.02% and 0.05%) are used to estimate commission in the PnL.
Example:

```toml
theme = 'dark'
lot_size = 50
lot_mult_1 = 1
lot_mult_2 = 2
lot_mult_3 = 4
lot_mult_4 = 8
maker_fee = 0.0002  # commission rate for limit orders (0.02%), used for PnL
taker_fee = 0.0005  # commission rate for market and stop orders (0.05%)
binance_access_key = 'Vb...'
binance_secret_key = '6V...'
sound = true
```

## ⚠️ Disclaimer

This software is provided for educational purposes only and is not financial advice.

**Trading involves substantial risk of loss.** You can lose some or all of your investment. The developers make no
guarantees about accuracy or reliability and are not liable for any losses or damages from using this software.

**Use at your own risk.** You are solely responsible for your trading decisions and ensuring compliance with applicable
laws and regulations.

By using this software, you accept all risks and responsibilities.
