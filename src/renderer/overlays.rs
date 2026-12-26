use super::Renderer;
use super::candles::nearest_candle_x;
use super::text::{LABEL_FONT, LABEL_HEIGHT, format_price};
use crate::bindings::BINDINGS;
use crate::models::{Color, Log, LogLevel, OrderSide};
use crate::trader::Trader;
use chrono::{TimeZone, Utc};
use raqote::{DrawOptions, DrawTarget, LineCap, LineJoin, PathBuilder, Point, Source, StrokeStyle};
use rust_decimal::Decimal;

/// What a left click at the cursor would do with the modifiers currently held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorAction {
    Price,
    LimitBuy,
    LimitSell,
    StopBuy,
    StopSell,
    Alert,
    Offline,
}

impl CursorAction {
    fn label(self) -> &'static str {
        match self {
            CursorAction::Price => "",
            CursorAction::LimitBuy => "LIMIT BUY ",
            CursorAction::LimitSell => "LIMIT SELL ",
            CursorAction::StopBuy => "STOP BUY ",
            CursorAction::StopSell => "STOP SELL ",
            CursorAction::Alert => "ALERT ",
            CursorAction::Offline => "OFFLINE ",
        }
    }
}

/// Mirrors the click handling in app.rs (`Input::read`, `App::apply`). The order side comes from `Trader::limit` /
/// `Trader::stop` themselves, so the preview cannot disagree with the order that is sent.
pub(crate) fn cursor_action(
    trader: &Trader,
    price: Decimal,
    ctrl: bool,
    shift: bool,
) -> CursorAction {
    if ctrl {
        if price <= Decimal::ZERO {
            return CursorAction::Price;
        }
        if !trader.is_online() {
            return CursorAction::Offline;
        }
        let (order, buy, sell) = if shift {
            (
                trader.stop(price),
                CursorAction::StopBuy,
                CursorAction::StopSell,
            )
        } else {
            (
                trader.limit(price),
                CursorAction::LimitBuy,
                CursorAction::LimitSell,
            )
        };
        match order.map(|o| o.order_side) {
            Some(OrderSide::Buy) => buy,
            Some(OrderSide::Sell) => sell,
            None => CursorAction::Price,
        }
    } else if shift && trader.bid.is_some() {
        CursorAction::Alert
    } else {
        CursorAction::Price
    }
}

pub(super) fn stroke_hline(
    dt: &mut DrawTarget,
    x1: f32,
    x2: f32,
    y: f32,
    color: Color,
    width: f32,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y);
    pb.line_to(x2, y);
    dt.stroke(
        &pb.finish(),
        &Source::Solid(color.into()),
        &StrokeStyle {
            width,
            cap: LineCap::Butt,
            join: LineJoin::Round,
            ..Default::default()
        },
        &DrawOptions::new(),
    );
}

/// Shown in the help overlay under the key bindings.
const HELP_NOTES: [(&str, &str); 2] = [
    ("Green / red lines", "buy / sell orders (stops dashed)"),
    ("Theme", "auto switches 06:00 / 20:00 local"),
];

/// Rows of the help overlay (`H`): every key binding, a blank row, then the notes.
fn help_rows() -> Vec<(&'static str, &'static str)> {
    BINDINGS
        .iter()
        .map(|b| (b.keys, b.description))
        .chain([("", "")])
        .chain(HELP_NOTES)
        .collect()
}

impl Renderer {
    /// Vertical crosshair line through the candle under the cursor and its volume bars. It
    /// snaps to the candle's center, which is the gap between its two bars.
    pub(super) fn draw_candle_cursor(&self, dt: &mut DrawTarget, x: i32, y: i32) {
        let area = self.layout.candles_area;
        if !(area.top..area.top + area.height).contains(&y) {
            return;
        }
        let Some(candle_x) = nearest_candle_x(area, x) else {
            return;
        };
        dt.fill_rect(
            candle_x as f32,
            area.top as f32,
            1.0,
            area.height as f32,
            &Source::Solid(self.color_schema.crosshair.into()),
            &DrawOptions::new(),
        );
    }

    pub(super) fn draw_cursor(
        &self,
        dt: &mut DrawTarget,
        trader: &Trader,
        y: i32,
        ctrl: bool,
        shift: bool,
    ) {
        // Stop above the interval/price strip and the volume panel under the candles.
        let area = self.layout.candles_area;
        let bottom = area.top + area.height - self.layout.volume_height - 24;
        if y < area.top || y >= bottom {
            return;
        }
        let price = self.px_to_price(y);
        let action = cursor_action(trader, price, ctrl, shift);
        let cs = &self.color_schema;
        let color = match action {
            CursorAction::Price => cs.crosshair,
            CursorAction::LimitBuy | CursorAction::StopBuy => cs.bid_bar,
            CursorAction::LimitSell | CursorAction::StopSell => cs.ask_bar,
            CursorAction::Alert => cs.alert,
            CursorAction::Offline => cs.status_warning,
        };
        let yf = y as f32 + 0.5;
        stroke_hline(dt, 0_f32, self.layout.width as f32, yf, color, 1.0);

        let text = format!("{}{}", action.label(), format_price(price, self.tick_size));
        let width = self.text_width(&text, LABEL_FONT) + 10_f32;
        let right = self.layout.width as f32 - 2_f32;
        let top = (yf - LABEL_HEIGHT / 2_f32)
            .clamp(area.top as f32, bottom as f32 - LABEL_HEIGHT)
            .round();
        self.draw_label(dt, &text, right - width, top, width, color, cs.background);
    }

    /// Previews the volume alert a Shift+click in the volume pane would set.
    pub(super) fn draw_volume_cursor(&self, dt: &mut DrawTarget, x: i32, y: i32) {
        let Some(volume) = self.click_target(x, y).volume.filter(|v| !v.is_zero()) else {
            return;
        };
        let area = self.layout.candles_area;
        let left = area.left as f32;
        let right = (area.left + area.width) as f32;
        let yf = y as f32 + 0.5;
        stroke_hline(dt, left, right, yf, self.color_schema.alert, 1.0);

        let text = format!("VOL ALERT {volume}");
        let width = self.text_width(&text, LABEL_FONT) + 10_f32;
        self.draw_volume_label(dt, &text, right - width - 2_f32, width, yf);
    }

    /// A label on an alert line at `y`, kept inside the volume pane.
    pub(super) fn draw_volume_label(
        &self,
        dt: &mut DrawTarget,
        text: &str,
        left: f32,
        width: f32,
        y: f32,
    ) {
        let area = self.layout.candles_area;
        let bottom = (area.top + area.height) as f32;
        let top = (y - LABEL_HEIGHT / 2_f32)
            .clamp(
                bottom - self.layout.volume_height as f32,
                bottom - LABEL_HEIGHT,
            )
            .round();
        let cs = &self.color_schema;
        self.draw_label(dt, text, left, top, width, cs.alert, cs.background);
    }

    /// Key bindings panel over the middle of the window, toggled with `H`, closed with `Esc`.
    pub(super) fn draw_help(&self, dt: &mut DrawTarget) {
        let cs = &self.color_schema;
        let font = LABEL_FONT + 2_f32;
        let row = 18_f32;
        let pad = 14_f32;
        let col_gap = 18_f32;
        let title = "Keys  (H or Esc to close)";
        let rows = help_rows();

        let key_width = rows
            .iter()
            .map(|(k, _)| self.text_width(k, font))
            .fold(0_f32, f32::max);
        let desc_width = rows
            .iter()
            .map(|(_, d)| self.text_width(d, font))
            .fold(self.text_width(title, font) - key_width - col_gap, f32::max);

        let width = (key_width + col_gap + desc_width + pad * 2_f32).round();
        let height = (row * (rows.len() as f32 + 1.5) + pad * 2_f32).round();
        let left = ((self.layout.width as f32 - width) / 2_f32)
            .max(0_f32)
            .round();
        let top = ((self.layout.height as f32 - height) / 2_f32)
            .max(0_f32)
            .round();

        // Dim everything behind the panel so it reads as modal.
        dt.fill_rect(
            0_f32,
            0_f32,
            self.layout.width as f32,
            self.layout.height as f32,
            &Source::Solid(cs.background.with_alpha(140).into()),
            &DrawOptions::new(),
        );
        dt.fill_rect(
            left - 1_f32,
            top - 1_f32,
            width + 2_f32,
            height + 2_f32,
            &Source::Solid(cs.border.into()),
            &DrawOptions::new(),
        );
        dt.fill_rect(
            left,
            top,
            width,
            height,
            &Source::Solid(cs.status_bar_background.into()),
            &DrawOptions::new(),
        );

        let mut baseline = top + pad + row - 5_f32;
        dt.draw_text(
            &self.font,
            font,
            title,
            Point::new(left + pad, baseline),
            &Source::Solid(cs.text_light.into()),
            &DrawOptions::new(),
        );
        baseline += row * 1.5;
        for (key, desc) in rows {
            dt.draw_text(
                &self.font,
                font,
                key,
                Point::new(left + pad, baseline),
                &Source::Solid(cs.scale_bar.into()),
                &DrawOptions::new(),
            );
            dt.draw_text(
                &self.font,
                font,
                desc,
                Point::new(left + pad + key_width + col_gap, baseline),
                &Source::Solid(cs.text_light.into()),
                &DrawOptions::new(),
            );
            baseline += row;
        }
    }

    pub(super) fn draw_lock_tag(&self, dt: &mut DrawTarget) {
        let area = self.layout.orders_area;
        let width = area.width as f32 - 4_f32;
        let cs = &self.color_schema;
        // Outline the price axis so the frozen state is visible at a glance.
        dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            2_f32,
            &Source::Solid(cs.status_warning.into()),
            &DrawOptions::new(),
        );
        self.draw_label(
            dt,
            "LOCKED",
            area.left as f32 + 2_f32,
            area.top as f32 + 4_f32,
            width,
            cs.status_warning,
            cs.background,
        );
    }

    pub(super) fn draw_toast(&self, dt: &mut DrawTarget, log: &Log) {
        let cs = &self.color_schema;
        let (tag, color) = match log.level {
            LogLevel::Info => ("INFO", cs.status_ok),
            LogLevel::Warning => ("WARN", cs.status_warning),
            LogLevel::Error(_) => ("ERROR", cs.status_critical),
        };
        let time = Utc
            .timestamp_millis_opt(log.created_at.milliseconds() as i64)
            .single()
            .map(|dt| dt.format("%H:%M:%S").to_string())
            .unwrap_or_default();

        let area = self.layout.candles_area;
        let left = (area.left + 8) as f32;
        let top = (area.top + 8) as f32;
        let height = 22_f32;
        let tag_text = format!("{tag} {time}");
        let tag_width = self.text_width(&tag_text, LABEL_FONT) + 12_f32;
        let max_message_width = area.width as f32 - 16_f32 - tag_width - 12_f32;
        if max_message_width <= 0_f32 {
            return;
        }
        let message = self.fit_text(&log.message, LABEL_FONT, max_message_width);
        let message_width = self.text_width(&message, LABEL_FONT) + 12_f32;

        dt.fill_rect(
            left - 1_f32,
            top - 1_f32,
            tag_width + message_width + 2_f32,
            height + 2_f32,
            &Source::Solid(color.into()),
            &DrawOptions::new(),
        );
        dt.fill_rect(
            left + tag_width,
            top,
            message_width,
            height,
            &Source::Solid(cs.status_bar_background.into()),
            &DrawOptions::new(),
        );
        let baseline = top + height / 2_f32 + 4_f32;
        dt.draw_text(
            &self.font,
            LABEL_FONT,
            &tag_text,
            Point::new(left + 6_f32, baseline),
            &Source::Solid(cs.background.into()),
            &DrawOptions::new(),
        );
        dt.draw_text(
            &self.font,
            LABEL_FONT,
            &message,
            Point::new(left + tag_width + 6_f32, baseline),
            &Source::Solid(cs.text_light.into()),
            &DrawOptions::new(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::prelude::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    fn trader(online: bool) -> Trader {
        let symbol = crate::models::Symbol {
            slug: "BTCUSDT".to_string(),
            tick_size: dec("0.1"),
            step_size: dec("0.001"),
            min_notional: dec("5"),
        };
        let mut t = Trader::new(
            symbol,
            crate::models::Orders::new(),
            [1, 2, 3, 4],
            dec("100"),
            None,
        );
        t.set_market(Some(dec("100")), Some(dec("101")), online);
        t
    }

    #[test]
    fn cursor_action_limit_side_follows_trader() {
        let t = trader(true);
        // Trader::limit compares against the bid (100), not the ask.
        assert_eq!(
            cursor_action(&t, dec("99.9"), true, false),
            CursorAction::LimitBuy
        );
        assert_eq!(
            cursor_action(&t, dec("100"), true, false),
            CursorAction::LimitSell
        );
        assert_eq!(
            cursor_action(&t, dec("100.5"), true, false),
            CursorAction::LimitSell
        );
    }

    #[test]
    fn cursor_action_stop_side_follows_trader() {
        let t = trader(true);
        assert_eq!(
            cursor_action(&t, dec("99.9"), true, true),
            CursorAction::StopSell
        );
        assert_eq!(
            cursor_action(&t, dec("100"), true, true),
            CursorAction::StopBuy
        );
    }

    #[test]
    fn cursor_action_alert_offline_and_plain() {
        let t = trader(true);
        assert_eq!(
            cursor_action(&t, dec("99"), false, true),
            CursorAction::Alert
        );
        assert_eq!(
            cursor_action(&t, dec("99"), false, false),
            CursorAction::Price
        );
        assert_eq!(
            cursor_action(&t, dec("0"), true, false),
            CursorAction::Price
        );
        assert_eq!(
            cursor_action(&trader(false), dec("99"), true, false),
            CursorAction::Offline
        );
    }

    #[test]
    fn help_rows_list_bindings_then_notes() {
        let rows = help_rows();
        assert_eq!(rows.len(), 19);
        assert_eq!(rows[0], ("+  /  -", "market buy / sell (lot x multiplier)"));
        assert_eq!(rows[14], ("Esc", "close this help"));
        assert_eq!(rows[15], ("Ctrl + Q / Cmd + Q", "exit the app"));
        assert_eq!(rows[16], ("", ""));
        assert_eq!(rows[18], ("Theme", "auto switches 06:00 / 20:00 local"));
    }
}
