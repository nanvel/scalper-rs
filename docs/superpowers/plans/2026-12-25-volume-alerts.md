# Volume Alerts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fire a one-shot alert when the current candle's volume reaches a level set by Shift+click in the volume pane.

**Architecture:** A `VolumeAlerts` model keeps one level per interval and is scanned by `App` against the last candle on screen. A `VolumeScale` converts between volume and pixels for the bars, the level line, the cursor preview and clicks. Clicks carry a `ClickTarget`, so the binding table can tell the volume pane from the rest of the window.

**Tech Stack:** Rust, minifb, raqote, rust_decimal

**Spec:** `docs/superpowers/specs/2026-12-25-volume-alerts-design.md`

## Global Constraints

- Only the last candle of the interval on screen can trigger; no new streams.
- One level per interval; it fires once and is removed. `C` clears all intervals.
- `Ctrl + click` and `Ctrl + Shift + click` keep their behaviour, in the volume pane too.
- Copy: `VOL ALERT <volume>`, `Volume alert triggered at <volume> (<interval>)`, `volume alert for the current interval`.
- No new dependencies. No `unwrap` outside tests (clippy denies it).
- Do not commit unless the user asks.

## Review Focus

- Click before candles load: nothing is set, and no hidden price alert appears (Tasks 2 and 3).
- Candles still belong to the previous interval: no level is set and nothing fires (Task 2).
- A reloaded history ends before the candle that was skipped: still no alert (Task 1).
- Raising a level far above recent volume: each click can go higher than the last (Task 3).
- Very small volumes (such as 0.00123): the level is not rounded to zero (Task 3).

---

### Task 1: Volume alert model

**Files:**
- Create: `src/models/volume_alerts.rs` (with unit tests)
- Modify: `src/models.rs` (module and `pub use volume_alerts::VolumeAlerts`)

**Interfaces:**
- Produces, on `VolumeAlerts` (derives `Default`):
  - `set(&mut self, interval: Interval, volume: Decimal, current: &Candle)`
  - `scan(&mut self, interval: Interval, current: &Candle) -> Option<Decimal>`: the level that fired
  - `level(&self, interval: Interval) -> Option<Decimal>`
  - `last_triggered(&self, interval: Interval) -> Option<Decimal>`
  - `clear(&mut self)`

- [ ] **Step 1: Write the failing tests.** Helper `candle(open_time_s: u64, volume: i64) -> Candle`. Tests:
  - `fires_once_at_the_level`: set M1 100 on `candle(60, 50)`. Scan with 99 gives `None`, with 100 gives `Some(100)`, with 150 gives `None`; `level` is `None` and `last_triggered` is `Some(100)`.
  - `levels_are_separate_per_interval`: set M1 100 and M5 500. Scanning M1 with 200 fires M1 only; the M5 level is still `Some(500)`.
  - `already_exceeded_waits_for_a_later_candle`: set 100 on `candle(60, 100)`. Scans of `candle(60, 200)` and `candle(0, 200)` give `None`; `candle(120, 100)` gives `Some(100)`.
  - `new_level_replaces_the_old_one_and_the_marker`: after one fires, `set` makes `last_triggered` `None`; a second `set` replaces the level.
  - `clear_drops_all_intervals`: levels and markers are `None` for M1 and M5.
- [ ] **Step 2:** Run `cargo test volume_alerts`. Expected: compile failure, `VolumeAlerts` not found.
- [ ] **Step 3: Implement.** Use `BTreeMap<Interval, Level>` for levels and `BTreeMap<Interval, Decimal>` for markers. `Level` holds `volume` and `skip_until: Option<Timestamp>`: the current candle's `open_time` when it is already at or above the level. A candle with `open_time <= skip_until` cannot fire.
- [ ] **Step 4:** Run `cargo test volume_alerts`. Expected: PASS.

### Task 2: Command, scanning and `C`

**Files:**
- Modify and test: `src/app.rs`

**Interfaces:**
- Consumes: `VolumeAlerts` from Task 1.
- Produces: `Command::SetVolumeAlert(Decimal)`, `App.volume_alerts: VolumeAlerts` (public). `App::scan_alerts` also scans volume.

- [ ] **Step 1: Write the failing tests.** Helper `Fixture::push_candle(&self, open_time_s: u64, volume: &str)` pushes to the shared candles. Tests:
  - `volume_alert_fires_once_with_sound`: push volume 50, set 100, push 100 on the same candle. `scan_alerts()` is true, then false. One log, `Volume alert triggered at 100 (1M)`, with sound `Sound::Alert`.
  - `volume_alert_ignores_candles_of_another_interval`: set 100 on M1, apply `IntervalUp` (the recording exchange leaves the candles on M1), push 200. `scan_alerts()` is false, and setting a level returns false and leaves M5 without one.
  - `volume_alert_needs_candles_and_a_positive_volume`: without candles, and with a candle but volume 0, `apply` returns false and `level(M1)` is `None`.
  - `cancel_all_clears_volume_alerts`: set a level on M1, apply `CancelAll`, `level(M1)` is `None`.
- [ ] **Step 2:** Run `cargo test app::`. Expected: compile failure, `SetVolumeAlert` not found.
- [ ] **Step 3: Implement.** Add `fn current_candle(&self) -> Option<Candle>`, which returns the last shared candle only when `CandlesState::interval == self.interval`. Setting and scanning both use it. Volume must be scanned even when bid or ask is missing.
- [ ] **Step 4:** Run `cargo test app::`. Expected: PASS.

### Task 3: Volume scale, drawing and click routing

**Files:**
- Create: `src/renderer/volume_scale.rs` (with unit tests)
- Modify: `src/renderer.rs`, `src/renderer/candles.rs`, `src/renderer/overlays.rs`, `src/models/layout.rs`, `src/app.rs`, `src/bindings.rs`, `src/main.rs`, `README.md`, `CHANGELOG.md`

**Interfaces:**
- Consumes: `VolumeAlerts` and `Command::SetVolumeAlert`.
- Produces:
  - `VolumeScale::new(max_volume: Decimal, level: Option<Decimal>, height: i32) -> Self`, plus `Default` (empty scale)
  - `VolumeScale::volume_to_px(&self, volume: Decimal) -> i32` and `px_to_volume(&self, px: i32) -> Decimal`; px is height above the pane's bottom
  - `Layout::volume_px(&self, x: i32, y: i32) -> Option<i32>`: height above the bottom, `None` outside the pane
  - `pub struct ClickTarget { pub price: Decimal, pub volume: Option<Decimal> }` in `renderer.rs`; `volume` is `Some` only in the volume pane
  - `Renderer::click_target(&self, x: i32, y: i32) -> ClickTarget`
  - `pub enum ClickArea { Any, Chart, Volume }` in `bindings.rs`, as a new `area` field of `Trigger::Click`
  - `fn click_command(trigger: &Trigger, target: ClickTarget, mods: Modifiers) -> Option<Command>` in `app.rs`

- [ ] **Step 1: Write the failing scale and layout tests.**
  - `tallest_bar_takes_80_percent`: `new(100, None, 80)` maps 100 to 64 px; 64 px to 100; 80 px to 125.
  - `high_level_stretches_the_scale`: `new(100, Some(200), 80)` maps 200 to 64 px; 80 px to 250.
  - `level_can_be_raised_again`: start at 100 and take `px_to_volume(80)` as the new level three times; each is higher than the last.
  - `small_volumes_keep_their_digits`: `new(0.00123, None, 80)` maps 64 px to 0.00123.
  - `empty_scale_maps_to_zero`: the default scale gives volume 0 and px 0.
  - `volume_px_covers_only_the_volume_pane` (800 x 600 layout: candles area 550 x 576): (0, 575) gives `Some(1)`, (549, 496) gives `Some(80)`; (0, 495), (0, 576) and (550, 500) give `None`.
- [ ] **Step 2: Write the failing routing test** `clicks_route_by_area` in `app.rs`. It collects `click_command` over `BINDINGS` for price 100:

  | modifiers | volume | commands |
  |---|---|---|
  | Shift | `None` | `[AddAlert(100)]` |
  | Shift | `Some(1250)` | `[SetVolumeAlert(1250)]` |
  | Shift | `Some(0)` | `[SetVolumeAlert(0)]` (ignored by `App`) |
  | Ctrl | `Some(1250)` | `[Limit(100)]` |
  | Ctrl+Shift | `Some(1250)` | `[Stop(100)]` |
  | none | `Some(1250)` | `[]` |

- [ ] **Step 3:** Run `cargo test`. Expected: compile failure on the new names.
- [ ] **Step 4: Implement the scale and routing.** The scale's top is `max(max_volume, level) / 0.8`. `px_to_volume` rounds to 3 significant digits and normalizes, so the label, the log and the level match. `Input::read` takes `impl Fn(i32, i32) -> ClickTarget`. Limit and stop use `Any`, the price alert `Chart`, the volume alert `Volume`.
- [ ] **Step 5: Implement the drawing.**
  - `render` takes `&VolumeAlerts`. `draw_candles` stores the `VolumeScale` on the renderer, and volume bars use it. `render` resets it to the default when there are no candles.
  - The level is a 1 px `color_schema.alert` line across the volume pane with its volume as a label on the right. The last-triggered marker is a 2 px line without a label, skipped above the pane's top.
  - `compose` takes `mouse: Option<(i32, i32)>`. In the volume pane, Shift without Ctrl draws the line across the pane and the `VOL ALERT <volume>` label, unless the volume is 0. Labels stay inside the pane.
- [ ] **Step 6: Update the texts.** Add the binding after the price alert, keys `Shift + click volume`. Add to the README: ``- `Shift + LBC` in the volume pane - volume alert for the current interval (fires once, on the current candle only)``. Add a changelog entry under `[Unreleased]`, in a new `### Added` section.
- [ ] **Step 7:** Run `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check`. Expected: all pass.
- [ ] **Step 8: Check in the running app** (`cargo run -- BTCUSDT --exchange binance_spot`; market data only, so quitting with `cleanup_on_shutdown` or pressing `C` cannot touch the futures account): preview, level line, firing on the current candle, the marker, a level kept across an interval change. `C` clears the line.
