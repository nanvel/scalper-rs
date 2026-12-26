//! What the user can ask for (`Command`), how window input turns into commands
//! (`Input`), and how commands change the app (`App`).

use crate::actions::{drain_orders, exit_position};
use crate::bindings::{BINDINGS, ClickArea, Trigger};
use crate::exchanges::Exchange;
use crate::models::{
    AlertTriggerType, Alerts, Candle, Interval, Log, LogLevel, LogManager, Order, SharedState,
    Sound, VolumeAlerts,
};
use crate::renderer::{ClickTarget, Renderer};
use crate::trader::Trader;
use minifb::{Key, KeyRepeat, MouseButton, MouseMode, Window};
use rust_decimal::Decimal;
use std::sync::mpsc::{Receiver, Sender};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    MarketBuy,
    MarketSell,
    Flat,
    Reverse,
    Limit(Decimal),
    Stop(Decimal),
    AddAlert(Decimal),
    /// Volume alert for the interval on screen.
    SetVolumeAlert(Decimal),
    CancelAll,
    /// Index into the configured lot multipliers.
    SetLotMultiplier(usize),
    ScaleIn,
    ScaleOut,
    IntervalUp,
    IntervalDown,
    ResetVolume,
    ToggleHelp,
    CloseHelp,
    DismissError,
}

impl Command {
    /// Orders that open or grow a position; refused while market data is offline.
    fn opens_position(self) -> bool {
        matches!(
            self,
            Command::MarketBuy
                | Command::MarketSell
                | Command::Reverse
                | Command::Limit(_)
                | Command::Stop(_)
        )
    }
}

/// Modifier keys held this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
}

impl Modifiers {
    pub fn read(window: &Window) -> Self {
        Self {
            ctrl: window.is_key_down(Key::LeftCtrl) || window.is_key_down(Key::RightCtrl),
            shift: window.is_key_down(Key::LeftShift) || window.is_key_down(Key::RightShift),
        }
    }
}

/// The command a click on `target` gives for this trigger, if it matches.
fn click_command(trigger: &Trigger, target: ClickTarget, mods: Modifiers) -> Option<Command> {
    let Trigger::Click {
        area,
        ctrl,
        shift,
        command,
    } = *trigger
    else {
        return None;
    };
    if ctrl != mods.ctrl || shift != mods.shift {
        return None;
    }
    let value = match area {
        ClickArea::Any => target.price,
        ClickArea::Chart if target.volume.is_none() => target.price,
        ClickArea::Chart => return None,
        ClickArea::Volume => target.volume?,
    };
    Some(command(value))
}

/// Turns window input into commands. Remembers the mouse button between frames so a
/// click fires once.
#[derive(Default)]
pub struct Input {
    left_was_pressed: bool,
}

impl Input {
    /// This frame's commands, in the order they apply. `click_target` maps the
    /// cursor's position to what is under it.
    pub fn read(
        &mut self,
        window: &Window,
        mods: Modifiers,
        click_target: impl Fn(i32, i32) -> ClickTarget,
    ) -> Vec<Command> {
        let left_pressed = window.get_mouse_down(MouseButton::Left);
        let clicked = if left_pressed && !self.left_was_pressed {
            window
                .get_mouse_pos(MouseMode::Clamp)
                .map(|(x, y)| click_target(x as i32, y as i32))
        } else {
            None
        };
        self.left_was_pressed = left_pressed;

        let mut commands = Vec::new();
        for trigger in BINDINGS.iter().flat_map(|b| b.triggers) {
            match *trigger {
                Trigger::Key {
                    key,
                    shift,
                    command,
                } => {
                    if window.is_key_pressed(key, KeyRepeat::No) && (!shift || mods.shift) {
                        commands.push(command);
                    }
                }
                Trigger::Click { .. } => {
                    commands.extend(clicked.and_then(|t| click_command(trigger, t, mods)));
                }
            }
        }
        // A lot change applies to orders sent in the same frame.
        commands.sort_by_key(|c| !matches!(c, Command::SetLotMultiplier(_)));
        commands
    }
}

/// The parts of the UI a command can change.
pub trait View {
    fn scale_in(&mut self);
    fn scale_out(&mut self);
    fn toggle_help(&mut self);
    fn close_help(&mut self);
    fn reset_volume_range(&mut self);
    fn dismiss_error(&mut self);
}

/// The window's `View`: the renderer plus the status bar's sticky error.
pub struct Screen<'a> {
    pub renderer: &'a mut Renderer,
    pub logs: &'a mut LogManager,
}

impl View for Screen<'_> {
    fn scale_in(&mut self) {
        self.renderer.scale_in();
    }
    fn scale_out(&mut self) {
        self.renderer.scale_out();
    }
    fn toggle_help(&mut self) {
        self.renderer.toggle_help();
    }
    fn close_help(&mut self) {
        self.renderer.close_help();
    }
    fn reset_volume_range(&mut self) {
        self.renderer.reset_volume_range();
    }
    fn dismiss_error(&mut self) {
        self.logs.dismiss();
    }
}

/// Trading state driven by commands and market updates.
pub struct App {
    pub trader: Trader,
    pub alerts: Alerts,
    pub volume_alerts: VolumeAlerts,
    pub interval: Interval,
    shared_state: SharedState,
    logs_sender: Sender<Log>,
    sl_triggered: bool,
}

impl App {
    pub fn new(
        trader: Trader,
        interval: Interval,
        shared_state: SharedState,
        logs_sender: Sender<Log>,
    ) -> Self {
        Self {
            trader,
            alerts: Alerts::new(),
            volume_alerts: VolumeAlerts::default(),
            interval,
            shared_state,
            logs_sender,
            sl_triggered: false,
        }
    }

    /// Consumes queued order updates and logs fills. Returns whether there were any.
    pub fn consume_orders(&mut self, rx: &Receiver<Order>) -> bool {
        let drained = drain_orders(rx, &mut self.trader);
        for order in drained.filled {
            self.log(LogLevel::Info, order.to_string(), Some(Sound::OrderFilled));
        }
        drained.any
    }

    /// The last candle, or `None` while the candles are not of the interval on screen.
    fn current_candle(&self) -> Option<Candle> {
        let candles = self.shared_state.candles.read();
        (candles.interval == self.interval)
            .then(|| candles.last())
            .flatten()
    }

    /// Fires price alerts crossed by the current bid / ask, and the volume alert reached by
    /// the current candle. Returns whether any fired.
    pub fn scan_alerts(&mut self) -> bool {
        let mut fired = false;
        if let (Some(bid), Some(ask)) = (self.trader.bid, self.trader.ask) {
            for alert in self.alerts.scan(bid, ask) {
                self.log(
                    LogLevel::Info,
                    format!("Price alert triggered at {:.8}", alert.price),
                    Some(Sound::Alert),
                );
                fired = true;
            }
        }
        // Only a live candle: reloaded history may still end on a past one.
        let live = self.shared_state.candles.read().online;
        if live
            && let Some(candle) = self.current_candle()
            && let Some(volume) = self.volume_alerts.scan(self.interval, &candle)
        {
            self.log(
                LogLevel::Info,
                format!(
                    "Volume alert triggered at {volume} ({})",
                    self.interval.slug()
                ),
                Some(Sound::Alert),
            );
            fired = true;
        }
        fired
    }

    /// Copies the best bid / ask and the connection state from the order book.
    pub fn sync_market(&mut self) {
        let order_book = self.shared_state.order_book.read();
        self.trader
            .set_market(order_book.bid(), order_book.ask(), order_book.online);
    }

    /// Applies one frame's commands in order. Returns whether the panels need a redraw.
    pub fn apply(
        &mut self,
        commands: &[Command],
        exchange: &dyn Exchange,
        view: &mut dyn View,
    ) -> bool {
        if commands.iter().any(|c| c.opens_position()) && !self.trader.is_online() {
            self.log(
                LogLevel::Warning,
                "Market data offline, order not sent".to_string(),
                None,
            );
        }
        let mut redraw = false;
        for &command in commands {
            redraw |= self.apply_one(command, exchange, view);
        }
        redraw
    }

    fn apply_one(
        &mut self,
        command: Command,
        exchange: &dyn Exchange,
        view: &mut dyn View,
    ) -> bool {
        let place = |order| {
            if let Some(order) = order {
                exchange.place_order(order);
            }
        };
        match command {
            Command::MarketBuy => {
                place(self.trader.market_buy());
                false
            }
            Command::MarketSell => {
                place(self.trader.market_sell());
                false
            }
            Command::Flat => {
                exit_position(&self.trader, exchange);
                false
            }
            Command::Reverse => {
                place(self.trader.reverse());
                false
            }
            Command::Limit(price) | Command::Stop(price) => {
                if price <= Decimal::ZERO {
                    return false;
                }
                if matches!(command, Command::Stop(_)) {
                    place(self.trader.stop(price));
                } else {
                    place(self.trader.limit(price));
                }
                true
            }
            Command::AddAlert(price) => {
                let Some(bid) = self.trader.bid else {
                    return false;
                };
                let trigger = if bid >= price {
                    AlertTriggerType::Lte
                } else {
                    AlertTriggerType::Gte
                };
                self.alerts.add_alert(price, trigger);
                true
            }
            Command::SetVolumeAlert(volume) => {
                let Some(candle) = self.current_candle() else {
                    return false;
                };
                if volume <= Decimal::ZERO {
                    return false;
                }
                self.volume_alerts.set(self.interval, volume, &candle);
                true
            }
            Command::CancelAll => {
                for o in self.trader.get_open_orders() {
                    exchange.cancel_order(o.clone());
                }
                self.alerts.clear();
                self.volume_alerts.clear();
                true
            }
            Command::SetLotMultiplier(index) => {
                self.trader.set_size_multiplier_index(index);
                false
            }
            Command::ScaleIn => {
                view.scale_in();
                true
            }
            Command::ScaleOut => {
                view.scale_out();
                true
            }
            Command::IntervalUp => self.set_interval(self.interval.up(), exchange),
            Command::IntervalDown => self.set_interval(self.interval.down(), exchange),
            Command::ResetVolume => {
                self.shared_state.order_flow.write().reset();
                view.reset_volume_range();
                false
            }
            Command::ToggleHelp => {
                view.toggle_help();
                false
            }
            Command::CloseHelp => {
                view.close_help();
                false
            }
            Command::DismissError => {
                view.dismiss_error();
                false
            }
        }
    }

    /// Returns whether the interval changed.
    fn set_interval(&mut self, interval: Interval, exchange: &dyn Exchange) -> bool {
        if interval == self.interval {
            return false;
        }
        self.interval = interval;
        exchange.set_interval(interval);
        true
    }

    /// Cancels all orders and flattens the position the first time the stop-loss is
    /// crossed; once per session. Returns whether it fired.
    pub fn check_stop_loss(&mut self, exchange: &dyn Exchange) -> bool {
        if self.sl_triggered || !self.trader.sl_breached() {
            return false;
        }
        self.sl_triggered = true;
        exit_position(&self.trader, exchange);
        self.log(
            LogLevel::Error("SL HIT".to_string()),
            format!("Stop-loss triggered at pnl: {:.2}", self.trader.get_pnl()),
            None,
        );
        true
    }

    fn log(&self, level: LogLevel, message: String, sound: Option<Sound>) {
        self.logs_sender.send(Log::new(level, message, sound)).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::orders::tests::{dec, order};
    use crate::models::{OrderSide, OrderStatus, OrderType, Orders, Timestamp};
    use crate::test_support::{RecordingExchange, filled, symbol, trader};
    use std::sync::mpsc;

    #[derive(Default)]
    struct RecordingView {
        calls: Vec<&'static str>,
    }

    impl View for RecordingView {
        fn scale_in(&mut self) {
            self.calls.push("scale_in");
        }
        fn scale_out(&mut self) {
            self.calls.push("scale_out");
        }
        fn toggle_help(&mut self) {
            self.calls.push("toggle_help");
        }
        fn close_help(&mut self) {
            self.calls.push("close_help");
        }
        fn reset_volume_range(&mut self) {
            self.calls.push("reset_volume_range");
        }
        fn dismiss_error(&mut self) {
            self.calls.push("dismiss_error");
        }
    }

    struct Fixture {
        app: App,
        exchange: RecordingExchange,
        view: RecordingView,
        logs: mpsc::Receiver<Log>,
    }

    impl Fixture {
        fn new(trader: Trader, online: bool) -> Self {
            let (tx, rx) = mpsc::channel();
            let mut app = App::new(trader, Interval::M1, SharedState::new(10, Interval::M1), tx);
            app.trader
                .set_market(Some(dec("100")), Some(dec("100.1")), online);
            Self {
                app,
                exchange: RecordingExchange::default(),
                view: RecordingView::default(),
                logs: rx,
            }
        }

        fn apply(&mut self, commands: &[Command]) -> bool {
            self.app.apply(commands, &self.exchange, &mut self.view)
        }

        fn logs(&self) -> Vec<Log> {
            self.logs.try_iter().collect()
        }

        /// Pushes to the shared candles, which stay on 1M: the exchange double does not
        /// switch them.
        fn push_candle(&self, open_time_s: u64, volume: &str) {
            let mut candles = self.app.shared_state.candles.write();
            candles.online = true;
            candles.push(Candle {
                open_time: Timestamp::from_seconds(open_time_s),
                open: dec("100"),
                high: dec("100"),
                low: dec("100"),
                close: dec("100"),
                volume: dec(volume),
                taker_buy_volume: Decimal::ZERO,
            });
        }
    }

    fn long(qty: &str) -> Trader {
        let mut t = trader();
        t.consume_order(filled("F1", OrderSide::Buy, qty));
        t
    }

    #[test]
    fn opening_orders_are_refused_offline_with_one_warning() {
        let mut f = Fixture::new(trader(), false);
        let redraw = f.apply(&[
            Command::MarketBuy,
            Command::MarketSell,
            Command::Reverse,
            Command::Limit(dec("99")),
        ]);
        assert!(f.exchange.placed.lock().is_empty());
        let logs = f.logs();
        assert_eq!(logs.len(), 1);
        assert!(matches!(logs[0].level, LogLevel::Warning));
        assert_eq!(logs[0].message, "Market data offline, order not sent");
        // A Ctrl+click still redraws, as before.
        assert!(redraw);
    }

    #[test]
    fn market_buy_online_places_order_without_warning() {
        let mut f = Fixture::new(trader(), true);
        assert!(!f.apply(&[Command::MarketBuy]));
        assert_eq!(f.exchange.placed.lock().len(), 1);
        assert!(f.logs().is_empty());
    }

    #[test]
    fn flat_is_allowed_offline() {
        let mut f = Fixture::new(long("2"), false);
        f.apply(&[Command::Flat]);
        let placed = f.exchange.placed.lock();
        assert_eq!(placed.len(), 1);
        let (ot, side, qty, reduce_only) = &placed[0];
        assert_eq!(*ot, OrderType::Market);
        assert!(matches!(side, OrderSide::Sell));
        assert_eq!(*qty, dec("2"));
        assert!(*reduce_only);
        assert!(f.logs().is_empty());
    }

    #[test]
    fn flat_cancels_open_orders() {
        let mut t = long("2");
        t.consume_order(order(
            "L1",
            OrderSide::Sell,
            OrderStatus::Pending,
            "0",
            false,
        ));
        let mut f = Fixture::new(t, true);
        f.apply(&[Command::Flat]);
        assert_eq!(*f.exchange.canceled.lock(), vec!["L1".to_string()]);
        assert_eq!(f.exchange.placed.lock().len(), 1);
    }

    #[test]
    fn flat_and_stop_loss_buy_back_a_short() {
        for stop_loss in [false, true] {
            let mut t = Trader::new(
                symbol(),
                Orders::new(),
                [1, 2, 3, 4],
                dec("100"),
                Some(dec("1")),
            );
            let mut short = filled("F1", OrderSide::Sell, "2");
            short.average_price = dec("90");
            t.consume_order(short);
            t.consume_order(order(
                "L1",
                OrderSide::Buy,
                OrderStatus::Pending,
                "0",
                false,
            ));
            let mut f = Fixture::new(t, true);
            if stop_loss {
                assert!(f.app.check_stop_loss(&f.exchange));
            } else {
                f.apply(&[Command::Flat]);
            }
            assert_eq!(*f.exchange.canceled.lock(), vec!["L1".to_string()]);
            assert_eq!(
                *f.exchange.placed.lock(),
                vec![(OrderType::Market, OrderSide::Buy, dec("2"), true)]
            );
        }
    }

    #[test]
    fn cancel_all_cancels_orders_and_clears_alerts() {
        let mut t = trader();
        t.consume_order(order(
            "L1",
            OrderSide::Buy,
            OrderStatus::Pending,
            "0",
            false,
        ));
        let mut f = Fixture::new(t, true);
        f.apply(&[Command::AddAlert(dec("105")), Command::AddAlert(dec("95"))]);
        assert_eq!(f.app.alerts.alerts.len(), 2);

        assert!(f.apply(&[Command::CancelAll]));
        assert!(f.app.alerts.alerts.is_empty());
        assert_eq!(*f.exchange.canceled.lock(), vec!["L1".to_string()]);
    }

    #[test]
    fn alert_direction_follows_bid() {
        let mut f = Fixture::new(trader(), true);
        f.apply(&[
            Command::AddAlert(dec("100")),
            Command::AddAlert(dec("100.1")),
        ]);
        let alerts = &f.app.alerts.alerts;
        assert!(matches!(alerts[0].trigger_type, AlertTriggerType::Lte));
        assert!(matches!(alerts[1].trigger_type, AlertTriggerType::Gte));
    }

    #[test]
    fn alert_needs_a_bid() {
        let (tx, _rx) = mpsc::channel();
        let mut app = App::new(
            trader(),
            Interval::M1,
            SharedState::new(10, Interval::M1),
            tx,
        );
        let exchange = RecordingExchange::default();
        let redraw = app.apply(
            &[Command::AddAlert(dec("100"))],
            &exchange,
            &mut RecordingView::default(),
        );
        assert!(!redraw);
        assert!(app.alerts.alerts.is_empty());
    }

    #[test]
    fn volume_alert_fires_once_with_sound() {
        let mut f = Fixture::new(trader(), true);
        f.push_candle(60, "50");
        assert!(f.apply(&[Command::SetVolumeAlert(dec("100"))]));
        assert!(!f.app.scan_alerts());

        f.push_candle(60, "100");
        assert!(f.app.scan_alerts());
        assert!(!f.app.scan_alerts());
        let logs = f.logs();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].message, "Volume alert triggered at 100 (1M)");
        assert!(matches!(logs[0].sound, Some(Sound::Alert)));
    }

    #[test]
    fn volume_alert_does_not_need_bid_and_ask() {
        let mut f = Fixture::new(trader(), true);
        f.app.trader.set_market(None, None, false);
        f.push_candle(60, "50");
        f.apply(&[Command::SetVolumeAlert(dec("100"))]);
        f.push_candle(60, "100");
        assert!(f.app.scan_alerts());
    }

    #[test]
    fn volume_alert_ignores_candles_of_another_interval() {
        let mut f = Fixture::new(trader(), true);
        f.push_candle(60, "50");
        f.apply(&[Command::SetVolumeAlert(dec("100")), Command::IntervalUp]);
        f.push_candle(60, "200");

        assert!(!f.app.scan_alerts());
        assert!(!f.apply(&[Command::SetVolumeAlert(dec("500"))]));
        assert_eq!(f.app.volume_alerts.level(Interval::M5), None);
        assert_eq!(f.app.volume_alerts.level(Interval::M1), Some(dec("100")));

        // Back on 1M, the level reached in the meantime fires.
        f.apply(&[Command::IntervalDown]);
        assert!(f.app.scan_alerts());
    }

    /// Reloaded history can end on a past candle until the stream sends the live one.
    #[test]
    fn volume_alert_waits_for_a_live_candle() {
        let mut f = Fixture::new(trader(), true);
        f.push_candle(120, "2");
        f.apply(&[Command::SetVolumeAlert(dec("100"))]);

        f.app.shared_state.candles.write().clear(Interval::M1);
        f.push_candle(60, "500");
        f.app.shared_state.candles.write().online = false;
        assert!(!f.app.scan_alerts());
        assert_eq!(f.app.volume_alerts.level(Interval::M1), Some(dec("100")));

        f.push_candle(120, "100");
        assert!(f.app.scan_alerts());
    }

    #[test]
    fn volume_alert_needs_candles_and_a_positive_volume() {
        let mut f = Fixture::new(trader(), true);
        assert!(!f.apply(&[Command::SetVolumeAlert(dec("100"))]));
        f.push_candle(60, "50");
        assert!(!f.apply(&[Command::SetVolumeAlert(Decimal::ZERO)]));
        assert_eq!(f.app.volume_alerts.level(Interval::M1), None);
    }

    #[test]
    fn cancel_all_clears_volume_alerts() {
        let mut f = Fixture::new(trader(), true);
        f.push_candle(60, "50");
        f.apply(&[Command::SetVolumeAlert(dec("100"))]);
        assert!(f.apply(&[Command::CancelAll]));
        assert_eq!(f.app.volume_alerts.level(Interval::M1), None);
    }

    #[test]
    fn clicks_route_by_area() {
        let commands = |ctrl, shift, volume: Option<&str>| -> Vec<Command> {
            let target = ClickTarget {
                price: dec("100"),
                volume: volume.map(dec),
            };
            BINDINGS
                .iter()
                .flat_map(|b| b.triggers)
                .filter_map(|t| click_command(t, target, Modifiers { ctrl, shift }))
                .collect()
        };
        let price = dec("100");
        assert_eq!(commands(false, true, None), [Command::AddAlert(price)]);
        assert_eq!(
            commands(false, true, Some("1250")),
            [Command::SetVolumeAlert(dec("1250"))]
        );
        // Before candles load: `App` ignores it, and it is not a price alert either.
        assert_eq!(
            commands(false, true, Some("0")),
            [Command::SetVolumeAlert(Decimal::ZERO)]
        );
        assert_eq!(commands(true, false, Some("1250")), [Command::Limit(price)]);
        assert_eq!(commands(true, true, Some("1250")), [Command::Stop(price)]);
        assert_eq!(commands(false, false, Some("1250")), []);
    }

    #[test]
    fn click_at_non_positive_price_does_nothing() {
        let mut f = Fixture::new(trader(), true);
        assert!(!f.apply(&[Command::Limit(Decimal::ZERO), Command::Stop(dec("-1"))]));
        assert!(f.exchange.placed.lock().is_empty());
    }

    #[test]
    fn stop_loss_fires_once() {
        let mut t = Trader::new(
            symbol(),
            Orders::new(),
            [1, 2, 3, 4],
            dec("100"),
            Some(dec("-10")),
        );
        t.consume_order(filled("F1", OrderSide::Buy, "2"));
        let mut f = Fixture::new(t, true);
        f.app
            .trader
            .set_market(Some(dec("90")), Some(dec("90.1")), true);

        assert!(f.app.check_stop_loss(&f.exchange));
        assert_eq!(f.exchange.placed.lock().len(), 1);
        let logs = f.logs();
        assert_eq!(logs.len(), 1);
        assert!(matches!(&logs[0].level, LogLevel::Error(m) if m == "SL HIT"));

        assert!(!f.app.check_stop_loss(&f.exchange));
        assert_eq!(f.exchange.placed.lock().len(), 1);
        assert!(f.logs().is_empty());
    }

    #[test]
    fn interval_change_redraws_only_when_it_changes() {
        let mut f = Fixture::new(trader(), true);
        assert!(!f.apply(&[Command::IntervalDown]));
        assert_eq!(f.app.interval, Interval::M1);
        assert!(f.apply(&[Command::IntervalUp]));
        assert_ne!(f.app.interval, Interval::M1);
    }

    #[test]
    fn view_commands_reach_the_view() {
        let mut f = Fixture::new(trader(), true);
        let redraw = f.apply(&[
            Command::ScaleIn,
            Command::ScaleOut,
            Command::ToggleHelp,
            Command::CloseHelp,
            Command::ResetVolume,
            Command::DismissError,
        ]);
        assert!(redraw);
        assert_eq!(
            f.view.calls,
            [
                "scale_in",
                "scale_out",
                "toggle_help",
                "close_help",
                "reset_volume_range",
                "dismiss_error"
            ]
        );
    }
}
