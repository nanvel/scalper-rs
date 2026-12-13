use crate::models::{
    Alerts, CandlesState, Color, ColorSchema, Interval, Layout, Log, LogLevel, OpenInterestState,
    Order, OrderBookState, OrderFlowState, OrderSide, OrderType, SharedState, Status, Theme,
    Timestamp,
};
use crate::trader::Trader;
use chrono::{TimeZone, Utc};
use f64_fixed::to_fixed_string;
use font_kit::font::Font;
use raqote::{
    DrawOptions, DrawTarget, LineCap, LineJoin, PathBuilder, Point, SolidSource, Source,
    StrokeStyle,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromStr, ToPrimitive};
use std::convert::Into;

/// Pixel coordinates are clamped to this range: far enough to be off-screen, small enough
/// that drawing code never overflows.
const PX_LIMIT: i32 = 1_000_000;

/// Converts a price to a y pixel. Prices too far from the center saturate off-screen
/// (above for higher prices, below for lower) instead of collapsing onto the center line.
pub(crate) fn price_to_px_raw(
    center_px: i32,
    center_price: Decimal,
    tick_size: Decimal,
    px_per_tick: Decimal,
    price: Decimal,
) -> i32 {
    let saturated = if price > center_price {
        -PX_LIMIT
    } else {
        PX_LIMIT
    };
    let offset = center_price
        .checked_sub(price)
        .and_then(|d| d.checked_div(tick_size))
        .and_then(|d| d.checked_mul(px_per_tick))
        .and_then(|d| d.to_i64());
    match offset {
        Some(offset) => (center_px as i64 + offset).clamp(-PX_LIMIT as i64, PX_LIMIT as i64) as i32,
        None => saturated,
    }
}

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

/// Mirrors the click handling in main.rs. The order side comes from `Trader::limit` /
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

/// Formats a price with as many decimals as the tick size has.
pub(crate) fn format_price(price: Decimal, tick_size: Decimal) -> String {
    let dp = tick_size.normalize().scale();
    format!("{:.*}", dp as usize, price.round_dp(dp))
}

fn stroke_hline(dt: &mut DrawTarget, x1: f32, x2: f32, y: f32, color: Color, width: f32) {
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

/// Short tag for an open order line, e.g. `LMT BUY 0.012` or `STP SELL 0.012`.
/// Shows the quantity still to fill.
pub(crate) fn order_tag(order: &Order) -> String {
    let kind = match order.order_type {
        OrderType::Limit => "LMT",
        OrderType::Stop => "STP",
        OrderType::Market => "MKT",
    };
    let side = match order.order_side {
        OrderSide::Buy => "BUY",
        OrderSide::Sell => "SELL",
    };
    let remaining = (order.quantity - order.executed_quantity).max(Decimal::ZERO);
    format!("{} {} {}", kind, side, remaining.normalize())
}

/// Moves labels of `height` apart so none overlap, keeping each as close to its wanted
/// top as possible and all of them within `min..=max - height`. Returns the new tops in
/// the order given.
pub(crate) fn stack_labels(wanted: &[f32], height: f32, min: f32, max: f32) -> Vec<f32> {
    let mut idx: Vec<usize> = (0..wanted.len()).collect();
    idx.sort_by(|&a, &b| wanted[a].total_cmp(&wanted[b]));
    let mut tops = vec![0_f32; wanted.len()];
    // Push down past the label above, then pull back up from the bottom edge.
    let mut next_free = min;
    for &i in &idx {
        tops[i] = wanted[i].max(next_free);
        next_free = tops[i] + height;
    }
    let mut limit = max - height;
    for &i in idx.iter().rev() {
        tops[i] = tops[i].min(limit);
        limit = tops[i] - height;
    }
    // Too many to fit: keep them inside from the top down, overlapping at the bottom.
    for t in tops.iter_mut() {
        *t = t.max(min);
    }
    tops
}

/// Formats a signed amount with an explicit sign, e.g. `+12.30` or `-0.40`.
fn signed(value: Decimal, dp: u32) -> String {
    let value = value.round_dp(dp);
    let sign = if value.is_sign_negative() && !value.is_zero() {
        "-"
    } else {
        "+"
    };
    format!("{}{:.*}", sign, dp as usize, value.abs())
}

/// Shown by the help overlay (`H`). Keep in step with the key handling in main.rs and
/// the README.
const KEY_BINDINGS: [(&str, &str); 17] = [
    ("+  /  -", "market buy / sell (lot x multiplier)"),
    ("0", "flatten the position"),
    ("R", "reverse the position"),
    ("1 2 3 4", "choose lot multiplier"),
    ("Ctrl + click", "limit order (Ctrl also locks the view)"),
    ("Ctrl + Shift + click", "stop order"),
    ("Shift + click", "price alert"),
    ("C", "cancel all orders, clear alerts"),
    ("Backspace", "dismiss the red status box"),
    ("Shift + Up / Down", "zoom price out / in"),
    ("Shift + Left / Right", "change interval"),
    ("N", "reset order flow and volume scale"),
    ("H", "show / hide this help"),
    ("Esc", "exit"),
    ("", ""),
    ("Green / red lines", "buy / sell orders (stops dashed)"),
    ("Theme", "auto switches 06:00 / 20:00 local"),
];

/// A run of status bar text in one colour.
type Span = (String, Color);

/// Font size used by the small overlay labels.
const LABEL_FONT: f32 = (14 * 72 / 96) as f32;
const LABEL_HEIGHT: f32 = 16.0;
/// Font size of the status bar text.
const STATUS_FONT: f32 = 13.0;

const PX_PER_TICK_CHOICES: [&str; 17] = [
    "0.01", "0.02", "0.05", "0.1", "0.2", "0.5", "1", "3", "5", "7", "9", "11", "13", "15", "17",
    "19", "21",
];

/// Horizontal advance of each printable ASCII character, in font units per em.
/// Measuring text through the font on every frame is too slow for the per-frame overlays.
struct GlyphAdvances {
    ascii: [f32; 95],
    fallback: f32,
}

impl GlyphAdvances {
    fn new(font: &Font) -> Self {
        let units_per_em = font.metrics().units_per_em as f32;
        let advance = |c: char| {
            font.glyph_for_char(c)
                .and_then(|g| font.advance(g).ok())
                .map(|v| v.x() / units_per_em)
        };
        let fallback = advance('0').unwrap_or(0.6);
        let mut ascii = [fallback; 95];
        for (i, a) in ascii.iter_mut().enumerate() {
            *a = advance((b' ' + i as u8) as char).unwrap_or(fallback);
        }
        Self { ascii, fallback }
    }

    fn width(&self, text: &str, size: f32) -> f32 {
        text.chars()
            .map(|c| {
                let i = c as usize;
                if (32..127).contains(&i) {
                    self.ascii[i - 32]
                } else {
                    self.fallback
                }
            })
            .sum::<f32>()
            * size
    }
}

pub struct Renderer {
    dt: DrawTarget,
    /// `dt` plus the per-frame overlays; reused so composing does not allocate.
    frame: DrawTarget,
    layout: Layout,
    font: Font,
    advances: GlyphAdvances,
    book_entry_range: Decimal,
    center_px: usize,
    center_price: Decimal,
    px_per_tick: Decimal,
    tick_size: Decimal,
    color_schema: ColorSchema,
    /// The configured theme (may be `Auto`) and what it resolved to last time it was checked.
    theme: Theme,
    resolved_theme: Theme,
    theme_checked: Timestamp,
    show_help: bool,
    candles_updated: Timestamp,
    order_book_updated: Timestamp,
    order_flow_updated: Timestamp,
    force_redraw: bool,
    balance: [Option<Decimal>; 100],
    balance_ts: Timestamp,
}

impl Renderer {
    pub fn new(width: usize, height: usize, tick_size: Decimal, theme: Theme, font: Font) -> Self {
        let resolved_theme = theme.resolve_now();
        let layout = Layout::new(width as i32, height as i32);
        let center_px = layout.center_px() as usize;
        Self {
            dt: DrawTarget::new(width as i32, height as i32),
            frame: DrawTarget::new(width as i32, height as i32),
            layout,
            advances: GlyphAdvances::new(&font),
            font,
            book_entry_range: Decimal::ZERO,
            center_px,
            center_price: Decimal::ZERO,
            px_per_tick: Decimal::from(1),
            tick_size,
            color_schema: ColorSchema::for_theme(resolved_theme),
            theme,
            resolved_theme,
            theme_checked: Timestamp::now(),
            show_help: false,
            candles_updated: Timestamp::from(0),
            order_book_updated: Timestamp::from(0),
            order_flow_updated: Timestamp::from(0),
            force_redraw: true,
            balance: [None; 100],
            balance_ts: Timestamp::now(),
        }
    }

    pub fn set_size(&mut self, width: usize, height: usize) {
        let width = width as i32;
        let height = height as i32;
        if self.layout.width != width || self.layout.height != height {
            self.layout = Layout::new(width, height);
            self.force_redraw = true;
            self.dt = DrawTarget::new(width, height);
            self.frame = DrawTarget::new(width, height);
            self.center_px = self.layout.center_px() as usize;
            self.center_price = Decimal::ZERO;
        }
    }

    pub fn scale_in(&mut self) {
        if let Some(pos) = PX_PER_TICK_CHOICES
            .iter()
            .position(|&x| Decimal::from_str(x).unwrap() == self.px_per_tick)
            && pos > 0
        {
            self.px_per_tick = Decimal::from_str(PX_PER_TICK_CHOICES[pos - 1]).unwrap();
            self.book_entry_range = Decimal::ZERO;
        }
    }

    pub fn scale_out(&mut self) {
        if let Some(pos) = PX_PER_TICK_CHOICES
            .iter()
            .position(|&x| Decimal::from_str(x).unwrap() == self.px_per_tick)
            && pos + 1 < PX_PER_TICK_CHOICES.len()
        {
            self.px_per_tick = Decimal::from_str(PX_PER_TICK_CHOICES[pos + 1]).unwrap();
            self.book_entry_range = Decimal::ZERO;
        }
    }

    pub fn price_to_px(&self, price: Decimal) -> i32 {
        price_to_px_raw(
            self.center_px as i32,
            self.center_price,
            self.tick_size,
            self.px_per_tick,
            price,
        )
    }

    pub fn px_to_price(&self, px: i32) -> Decimal {
        self.center_price
            - (Decimal::from(px - (self.center_px as i32)) / self.px_per_tick).round()
                * self.tick_size
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        shared_state: &SharedState,
        trader: &Trader,
        status: Status,
        interval: Interval,
        alerts: &Alerts,
        locked: bool,
        force_redraw: bool,
    ) {
        if force_redraw {
            self.force_redraw = true;
        }
        self.refresh_theme();

        let price;
        if let Some(last_candle) = shared_state.candles.read().unwrap().last() {
            price = last_candle.close;
        } else {
            return;
        }
        if self.center_price == Decimal::ZERO {
            self.center_price = price;
        }
        if !locked {
            self.adjust_center(price);
        }

        let candles_updated = shared_state.candles.read().unwrap().updated;
        let order_book_updated = shared_state.order_book.read().unwrap().updated;
        let order_flow_updated = shared_state.order_flow.read().unwrap().updated;

        let scale_step = self.scale_step();

        if self.candles_updated != candles_updated || self.force_redraw {
            self.draw_orders(trader, price, scale_step, alerts);
            self.draw_candles(
                &shared_state.candles.read().unwrap(),
                &shared_state.open_interest.read().unwrap(),
                scale_step,
                &interval,
            );
            self.candles_updated = candles_updated;
        }

        if self.order_book_updated != order_book_updated || self.force_redraw {
            self.draw_order_book(&shared_state.order_book.read().unwrap());
            self.order_book_updated = order_book_updated;
        }

        if self.order_flow_updated != order_flow_updated || self.force_redraw {
            {
                let order_flow_state = shared_state.order_flow.read().unwrap();
                let balance = order_flow_state.get_balance();
                if order_flow_state.updated.seconds() / 60 > self.balance_ts.seconds() / 60 {
                    for i in (1..self.balance.len()).rev() {
                        self.balance[i] = self.balance[i - 1];
                    }
                    self.balance[0] = Some(balance);
                    self.balance_ts = order_flow_updated;
                }
                self.draw_order_flow(&order_flow_state);
                self.draw_order_flow_balance(balance);
            }
            self.order_flow_updated = order_flow_updated;
        }

        self.draw_status(&status, trader);

        self.force_redraw = false;
    }

    fn draw_orders(
        &mut self,
        trader: &Trader,
        price: Decimal,
        scale_step: Decimal,
        alerts: &Alerts,
    ) {
        let area = self.layout.orders_area;

        self.dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            area.height as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        // scale
        let tick_price = (self.center_price / scale_step).floor() * scale_step;

        self.dt.draw_text(
            &self.font,
            (14 * 72 / 96) as f32,
            &to_fixed_string(tick_price.to_f64().unwrap(), 8),
            Point::new(
                (area.left + 4) as f32,
                self.price_to_px(tick_price) as f32 + 4_f32,
            ),
            &Source::Solid(self.color_schema.text_light.into()),
            &DrawOptions::new(),
        );

        for i in 1..5 {
            let tp = tick_price + scale_step * Decimal::from(i);
            self.dt.draw_text(
                &self.font,
                (14 * 72 / 96) as f32,
                &to_fixed_string(tp.to_f64().unwrap(), 8),
                Point::new((area.left + 4) as f32, self.price_to_px(tp) as f32 + 4_f32),
                &Source::Solid(self.color_schema.text_light.into()),
                &DrawOptions::new(),
            );
        }

        for i in 1..5 {
            let tp = tick_price - scale_step * Decimal::from(i);
            self.dt.draw_text(
                &self.font,
                (14 * 72 / 96) as f32,
                &to_fixed_string(tp.to_f64().unwrap(), 8),
                Point::new((area.left + 4) as f32, self.price_to_px(tp) as f32 + 4_f32),
                &Source::Solid(self.color_schema.text_light.into()),
                &DrawOptions::new(),
            );
        }

        // current price line
        let mut pb = PathBuilder::new();
        pb.move_to(area.left as f32 + 3_f32, self.price_to_px(price) as f32);
        pb.line_to(
            (area.left + area.width) as f32 - 1_f32,
            self.price_to_px(price) as f32,
        );
        let path = pb.finish();

        self.dt.stroke(
            &path,
            &Source::Solid(self.color_schema.crosshair.into()),
            &StrokeStyle {
                width: 1.0,
                cap: LineCap::Round,
                join: LineJoin::Round,
                ..Default::default()
            },
            &DrawOptions::new(),
        );

        // orders: limits solid, stops dashed
        for order in trader.get_open_orders() {
            let color = match order.order_side {
                OrderSide::Buy => self.color_schema.bid_bar,
                OrderSide::Sell => self.color_schema.ask_bar,
            };

            let y = self.price_to_px(order.price);

            let mut pb = PathBuilder::new();
            pb.move_to((area.left + area.width / 2) as f32 - 1_f32, y as f32);
            pb.line_to((area.left + area.width - 1) as f32 + 3_f32, y as f32);
            let path = pb.finish();

            let dash_array = if order.order_type == OrderType::Stop {
                vec![3.0, 3.0]
            } else {
                Vec::new()
            };
            self.dt.stroke(
                &path,
                &Source::Solid(color.into()),
                &StrokeStyle {
                    width: 1.0,
                    cap: LineCap::Butt,
                    join: LineJoin::Round,
                    dash_array,
                    ..Default::default()
                },
                &DrawOptions::new(),
            );
        }

        for price_alert in alerts.alerts.iter() {
            let y = self.price_to_px(price_alert.price);

            let mut pb = PathBuilder::new();
            pb.move_to((area.left + area.width / 2) as f32 - 1_f32, y as f32);
            pb.line_to((area.left + area.width - 1) as f32 + 3_f32, y as f32);
            let path = pb.finish();

            self.dt.stroke(
                &path,
                &Source::Solid(self.color_schema.alert.into()),
                &StrokeStyle {
                    width: 1.0,
                    cap: LineCap::Round,
                    join: LineJoin::Round,
                    ..Default::default()
                },
                &DrawOptions::new(),
            );
        }

        // Last fill: a small triangle at the left of the price axis, pointing at the price.
        // The position's average entry is the full-width line drawn in `compose`.
        if let Some(order) = trader.get_last_closed_order() {
            let color = match order.order_side {
                OrderSide::Buy => self.color_schema.bid_bar,
                OrderSide::Sell => self.color_schema.ask_bar,
            };

            let y = self.price_to_px(order.average_price) as f32;
            let x = area.left as f32 + 1_f32;
            let mut pb = PathBuilder::new();
            pb.move_to(x, y - 4_f32);
            pb.line_to(x + 6_f32, y);
            pb.line_to(x, y + 4_f32);
            pb.close();
            self.dt.fill(
                &pb.finish(),
                &Source::Solid(color.into()),
                &DrawOptions::new(),
            );
        }

        if let Some(alert) = alerts.last_triggered {
            let y = self.price_to_px(alert.price);
            let mut pb = PathBuilder::new();
            pb.move_to(area.left as f32 + 3_f32, y as f32);
            pb.line_to((area.left + area.width) as f32 - 1_f32, y as f32);
            let path = pb.finish();

            self.dt.stroke(
                &path,
                &Source::Solid(self.color_schema.alert.into()),
                &StrokeStyle {
                    width: 2.0,
                    cap: LineCap::Round,
                    join: LineJoin::Round,
                    ..Default::default()
                },
                &DrawOptions::new(),
            );
        }

        if let Some(sl_price) = trader.get_sl_price() {
            let y = self.price_to_px(sl_price);
            let mut pb = PathBuilder::new();
            pb.move_to(area.left as f32 + 3_f32, y as f32);
            pb.line_to((area.left + area.width) as f32 - 1_f32, y as f32);
            let path = pb.finish();

            self.dt.stroke(
                &path,
                &Source::Solid(self.color_schema.sl_line.into()),
                &StrokeStyle {
                    width: 2.0,
                    cap: LineCap::Round,
                    join: LineJoin::Round,
                    ..Default::default()
                },
                &DrawOptions::new(),
            );
        }
    }

    fn draw_status(&mut self, status: &Status, trader: &Trader) {
        let area = self.layout.status_area;

        self.dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            area.height as f32,
            &Source::Solid(self.color_schema.status_bar_background.into()),
            &DrawOptions::new(),
        );

        // Boxes only for states that need attention: nothing when all is well.
        let mut boxes = Vec::new();
        if let Status::Critical(msg) = status {
            boxes.push((msg.as_str(), self.color_schema.status_critical));
        }
        if !trader.is_online() {
            boxes.push(("OFFLINE", self.color_schema.status_warning));
        }

        let font_size = STATUS_FONT;
        let mut boxes_right = area.left as f32;
        for (text, color) in boxes {
            let text_width = self.text_width(text, font_size);
            let box_width = (text_width + 16_f32).round();
            self.dt.fill_rect(
                boxes_right,
                area.top as f32,
                box_width,
                area.height as f32,
                &Source::Solid(color.into()),
                &DrawOptions::new(),
            );
            self.dt.draw_text(
                &self.font,
                font_size,
                text,
                Point::new(boxes_right + 8_f32, (area.top + area.height / 2 + 4) as f32),
                &Source::Solid(self.color_schema.background.into()),
                &DrawOptions::new(),
            );
            boxes_right += box_width;
        }

        let baseline = (area.top + area.height / 2 + 4) as f32;
        let gap = 16_f32;

        // Clock on the right.
        let clock = Utc::now().format("%H:%M:%S UTC").to_string();
        let clock_width = self.text_width(&clock, font_size);
        let clock_left = (area.left + area.width) as f32 - clock_width - 8_f32;
        self.dt.draw_text(
            &self.font,
            font_size,
            &clock,
            Point::new(clock_left, baseline),
            &Source::Solid(self.color_schema.crosshair.into()),
            &DrawOptions::new(),
        );

        // Segments between the status box and the clock, dropped lowest priority first
        // (bigger number) when they don't fit.
        let segments = self.status_segments(trader);
        let widths: Vec<f32> = segments
            .iter()
            .map(|(_, spans)| {
                spans
                    .iter()
                    .map(|(text, _)| self.text_width(text, font_size))
                    .sum()
            })
            .collect();
        let left = boxes_right + 10_f32;
        let available = clock_left - gap - left;
        let mut shown = vec![true; segments.len()];
        let total = |shown: &[bool]| -> f32 {
            let n = shown.iter().filter(|&&s| s).count() as f32;
            widths
                .iter()
                .zip(shown)
                .filter(|(_, s)| **s)
                .map(|(w, _)| *w)
                .sum::<f32>()
                + gap * (n - 1_f32).max(0_f32)
        };
        let mut by_priority: Vec<usize> = (0..segments.len()).collect();
        by_priority.sort_by_key(|&i| std::cmp::Reverse(segments[i].0));
        for i in by_priority {
            if total(&shown) <= available {
                break;
            }
            shown[i] = false;
        }

        let mut x = left;
        let mut first = true;
        for ((_, spans), _) in segments.iter().zip(&shown).filter(|(_, s)| **s) {
            if !first {
                self.dt.fill_rect(
                    (x - gap / 2_f32).round(),
                    (area.top + 5) as f32,
                    1_f32,
                    (area.height - 10) as f32,
                    &Source::Solid(self.color_schema.border.into()),
                    &DrawOptions::new(),
                );
            }
            first = false;
            for (text, color) in spans {
                self.dt.draw_text(
                    &self.font,
                    font_size,
                    text,
                    Point::new(x, baseline),
                    &Source::Solid((*color).into()),
                    &DrawOptions::new(),
                );
                x += self.text_width(text, font_size);
            }
            x += gap;
        }
    }

    /// Status bar segments as (drop priority, coloured spans). Priority 0 is never dropped.
    fn status_segments(&self, trader: &Trader) -> Vec<(u8, Vec<Span>)> {
        let cs = &self.color_schema;
        let label = cs.crosshair;
        let value = cs.text_light;
        let pnl_color = |v: Decimal| {
            if v > Decimal::ZERO {
                cs.bullish_candle
            } else if v < Decimal::ZERO {
                cs.bearish_candle
            } else {
                value
            }
        };

        let position = trader.get_position();
        let lots = trader.get_lots().abs();
        let lots = if lots >= 1.0 {
            lots.to_string()
        } else {
            "<1".to_string()
        };
        let side = if position > Decimal::ZERO {
            (format!("LONG {}", lots), cs.bullish_candle)
        } else if position < Decimal::ZERO {
            (format!("SHORT {}", lots), cs.bearish_candle)
        } else {
            ("FLAT".to_string(), label)
        };

        let pnl = trader.get_pnl();
        let fee = trader.get_commission();
        let fee_text = if fee.is_zero() {
            "0.00".to_string()
        } else {
            signed(-fee, 2)
        };
        let multiplier = trader.get_size_multiplier();
        // A raised multiplier stands out so a bigger order is never a surprise.
        let multiplier_color = if multiplier > 1 {
            cs.status_warning
        } else {
            value
        };

        let pending = trader.get_open_orders().len();
        let pending_color = if pending > 0 { value } else { label };

        vec![
            (
                0,
                vec![
                    side,
                    (format!("  {}", pending), pending_color),
                    (" pending".to_string(), label),
                ],
            ),
            (
                2,
                vec![
                    ("LOT ".to_string(), label),
                    (trader.size_quote.normalize().to_string(), value),
                    (format!(" x{}", multiplier), multiplier_color),
                ],
            ),
            (
                0,
                vec![
                    ("PNL ".to_string(), label),
                    (signed(pnl, 2), pnl_color(pnl)),
                ],
            ),
            (1, vec![("fee ".to_string(), label), (fee_text, value)]),
        ]
    }

    fn draw_order_flow(&mut self, order_flow_state: &OrderFlowState) {
        let area = self.layout.order_flow_area;

        self.dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            (area.height - self.layout.volume_height) as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        let left = area.left as f32;
        let right = (area.left + area.width) as f32 - 10_f32;
        let max_width = Decimal::from((right - left) as u32);

        let mut buy_buckets: Vec<Decimal> = vec![Decimal::ZERO; area.height as usize];
        let mut sell_buckets: Vec<Decimal> = vec![Decimal::ZERO; area.height as usize];

        for (price, quantity) in order_flow_state.buys.iter() {
            let price_diff = (self.center_price - *price) / self.tick_size;
            let px_offset = (price_diff * self.px_per_tick).to_i32().unwrap_or(0);
            let y = self.center_px as i32 + px_offset;
            if y < 0 || y >= area.height {
                continue;
            }
            buy_buckets[y as usize] += *quantity;
        }

        for (price, quantity) in order_flow_state.sells.iter() {
            let price_diff = (self.center_price - *price) / self.tick_size;
            let px_offset = (price_diff * self.px_per_tick).to_i32().unwrap_or(0);
            let y = self.center_px as i32 + px_offset;
            if y < 0 || y >= area.height {
                continue;
            }
            sell_buckets[y as usize] += *quantity;
        }

        let max_val = buy_buckets
            .iter()
            .cloned()
            .max()
            .unwrap_or(Decimal::ZERO)
            .max(sell_buckets.iter().cloned().max().unwrap_or(Decimal::ZERO))
            .max(self.book_entry_range);

        if max_val.is_zero() {
            return;
        }

        self.book_entry_range = max_val;

        for (i, val) in buy_buckets.iter().enumerate() {
            if val.is_zero() {
                continue;
            }
            let width = (val / max_val * max_width).to_f32().unwrap_or(0.0);
            let y = i as f32 + area.top as f32;

            if self.px_per_tick == Decimal::from(3) {
                self.dt.fill_rect(
                    left,
                    y - 1.0,
                    width,
                    3.0,
                    &Source::Solid(self.color_schema.volume_buy.into()),
                    &DrawOptions::new(),
                );
            } else if self.px_per_tick >= Decimal::from(5) {
                self.dt.fill_rect(
                    left,
                    y - (self.px_per_tick.to_f32().unwrap() / 2.0).floor(),
                    width,
                    self.px_per_tick.to_f32().unwrap() - 2.0,
                    &Source::Solid(self.color_schema.volume_buy.into()),
                    &DrawOptions::new(),
                );
            } else {
                self.dt.fill_rect(
                    left,
                    y,
                    width,
                    1.0,
                    &Source::Solid(self.color_schema.volume_buy.into()),
                    &DrawOptions::new(),
                );
            }
        }

        for (i, val) in sell_buckets.iter().enumerate() {
            if val.is_zero() {
                continue;
            }
            let width = (val / max_val * max_width).to_f32().unwrap_or(0.0);
            let y = i as f32 + area.top as f32;

            if self.px_per_tick == Decimal::from(3) {
                self.dt.fill_rect(
                    left,
                    y - 1.0,
                    width,
                    3.0,
                    &Source::Solid(self.color_schema.volume_sell.into()),
                    &DrawOptions::new(),
                );
            } else if self.px_per_tick >= Decimal::from(5) {
                self.dt.fill_rect(
                    left,
                    y - (self.px_per_tick.to_f32().unwrap() / 2.0).floor(),
                    width,
                    self.px_per_tick.to_f32().unwrap() - 2.0,
                    &Source::Solid(self.color_schema.volume_sell.into()),
                    &DrawOptions::new(),
                );
            } else {
                self.dt.fill_rect(
                    left,
                    y,
                    width,
                    1.0,
                    &Source::Solid(self.color_schema.volume_sell.into()),
                    &DrawOptions::new(),
                );
            }
        }
    }

    fn draw_order_flow_balance(&mut self, balance: Decimal) {
        let area = self.layout.order_flow_area;
        let height = self.layout.volume_height;

        self.dt.fill_rect(
            area.left as f32,
            (area.top + area.height - height) as f32,
            area.width as f32,
            height as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        self.dt.fill_rect(
            area.left as f32,
            (area.top + area.height - height) as f32,
            area.width as f32 - 1_f32,
            1.,
            &Source::Solid(self.color_schema.border.into()),
            &DrawOptions::new(),
        );

        self.dt.fill_rect(
            (area.left + (area.width / 2)) as f32,
            (area.top + area.height - height) as f32,
            1.,
            height as f32 - 6_f32,
            &Source::Solid(self.color_schema.border.into()),
            &DrawOptions::new(),
        );

        let width = (area.width - 2) as f32 * balance.to_f32().unwrap();
        self.dt.fill_rect(
            area.left as f32,
            (area.top + area.height - 5) as f32,
            width - 1_f32,
            5.,
            &Source::Solid(self.color_schema.bid_bar.into()),
            &DrawOptions::new(),
        );
        self.dt.fill_rect(
            area.left as f32 + width + 1_f32,
            (area.top + area.height - 5) as f32,
            area.width as f32 - width - 3_f32,
            5.,
            &Source::Solid(self.color_schema.ask_bar.into()),
            &DrawOptions::new(),
        );

        let limit = (height - 8) / 3;
        for (i, bal) in self.balance.iter().enumerate().take(limit as usize) {
            if let Some(bal) = bal {
                let width = area.width as f32 * bal.to_f32().unwrap();
                let color = if *bal > (Decimal::from_str("0.5").unwrap()) {
                    self.color_schema.bid_bar
                } else {
                    self.color_schema.ask_bar
                };
                self.dt.fill_rect(
                    area.left as f32 + width - 1_f32,
                    (area.top + area.height) as f32 - 8_f32 - (i as f32 * 3.0),
                    3_f32,
                    2.,
                    &Source::Solid(color.into()),
                    &DrawOptions::new(),
                );
            }
        }
    }

    fn draw_order_book(&mut self, order_book_state: &OrderBookState) {
        let area = self.layout.order_book_area;

        self.dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            area.height as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        let left = area.left as f32;
        let right = (area.left + area.width) as f32 - 10.0;
        let max_width = Decimal::from((right - left) as u32);

        let mut bid_buckets: Vec<Decimal> = vec![Decimal::ZERO; area.height as usize];
        let mut ask_buckets: Vec<Decimal> = vec![Decimal::ZERO; area.height as usize];

        for (price, quantity) in order_book_state.bids.iter() {
            let price_diff = (self.center_price - *price) / self.tick_size;
            let px_offset = (price_diff * self.px_per_tick).to_i32().unwrap_or(0);
            let y = self.center_px as i32 + px_offset;
            if y < 0 || y >= area.height {
                continue;
            }

            bid_buckets[y as usize] += *quantity;
        }

        for (price, quantity) in order_book_state.asks.iter() {
            let price_diff = (self.center_price - *price) / self.tick_size;
            let px_offset = (price_diff * self.px_per_tick).to_i32().unwrap_or(0);
            let y = self.center_px as i32 + px_offset;
            if y < 0 || y >= area.height {
                continue;
            }

            ask_buckets[y as usize] += *quantity;
        }

        let max_val = bid_buckets
            .iter()
            .cloned()
            .max()
            .unwrap_or(Decimal::ZERO)
            .max(ask_buckets.iter().cloned().max().unwrap_or(Decimal::ZERO))
            .max(self.book_entry_range);
        if max_val.is_zero() {
            return;
        }

        self.book_entry_range = max_val;

        for (i, val) in bid_buckets.iter().enumerate() {
            if val.is_zero() {
                continue;
            }

            let width = (val / max_val * max_width).to_f32().unwrap_or(0.0);
            let y = i as f32 + area.top as f32;

            if self.px_per_tick == Decimal::from(3) {
                self.dt.fill_rect(
                    left,
                    y - 1.0,
                    width,
                    3.0,
                    &Source::Solid(self.color_schema.bid_bar.into()),
                    &DrawOptions::new(),
                );
            } else if self.px_per_tick >= Decimal::from(5) {
                self.dt.fill_rect(
                    left,
                    y - (self.px_per_tick.to_f32().unwrap() / 2.0).floor(),
                    width,
                    self.px_per_tick.to_f32().unwrap() - 2.0,
                    &Source::Solid(self.color_schema.bid_bar.into()),
                    &DrawOptions::new(),
                );
            } else {
                self.dt.fill_rect(
                    left,
                    y,
                    width,
                    1.0,
                    &Source::Solid(self.color_schema.bid_bar.into()),
                    &DrawOptions::new(),
                );
            }
        }

        for (i, val) in ask_buckets.iter().enumerate() {
            if val.is_zero() {
                continue;
            }

            let width = (val / max_val * max_width).to_f32().unwrap_or(0.0);
            let y = i as f32 + area.top as f32;

            if self.px_per_tick == Decimal::from(3) {
                self.dt.fill_rect(
                    left,
                    y - 1.0,
                    width,
                    3.0,
                    &Source::Solid(self.color_schema.ask_bar.into()),
                    &DrawOptions::new(),
                );
            } else if self.px_per_tick >= Decimal::from(5) {
                self.dt.fill_rect(
                    left,
                    y - (self.px_per_tick.to_f32().unwrap() / 2.0).floor(),
                    width,
                    self.px_per_tick.to_f32().unwrap() - 2.0,
                    &Source::Solid(self.color_schema.ask_bar.into()),
                    &DrawOptions::new(),
                );
            } else {
                self.dt.fill_rect(
                    left,
                    y,
                    width,
                    1.0,
                    &Source::Solid(self.color_schema.ask_bar.into()),
                    &DrawOptions::new(),
                );
            }
        }
    }

    fn draw_candles(
        &mut self,
        candles_state: &CandlesState,
        open_interest_state: &OpenInterestState,
        scale_step: Decimal,
        interval: &Interval,
    ) {
        let area = self.layout.candles_area;
        self.dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            area.height as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        let candles = candles_state.to_vec();
        if candles.is_empty() {
            return;
        }

        let current_price = candles.last().unwrap().close;

        let candle_width = 15;
        let body_width = 11;
        let volume_height = self.layout.volume_height;
        let limit = area.width / candle_width;

        for (i, candle) in candles.iter().rev().enumerate().take(limit as usize) {
            let x = area.width + area.left - (i as i32) * candle_width - 15;

            let open_y = self.price_to_px(candle.open);
            let close_y = self.price_to_px(candle.close);
            let high_y = self.price_to_px(candle.high);
            let low_y = self.price_to_px(candle.low);

            let color: SolidSource = if candle.is_bullish() {
                self.color_schema.bullish_candle.into()
            } else {
                self.color_schema.bearish_candle.into()
            };

            let mut pb = PathBuilder::new();
            pb.move_to(x as f32, high_y as f32);
            pb.line_to(x as f32, low_y as f32);
            let path = pb.finish();

            self.dt.stroke(
                &path,
                &Source::Solid(color),
                &StrokeStyle {
                    width: 1.,
                    cap: LineCap::Round,
                    join: LineJoin::Round,
                    ..Default::default()
                },
                &DrawOptions::new(),
            );

            // Draw body (open-close rectangle)
            let body_top = open_y.min(close_y);
            let body_bottom = open_y.max(close_y);
            let body_height = (body_bottom - body_top).max(1);

            let mut pb = PathBuilder::new();
            pb.rect(
                (x - body_width / 2) as f32,
                body_top as f32,
                body_width as f32,
                body_height as f32,
            );
            let path = pb.finish();

            self.dt
                .fill(&path, &Source::Solid(color), &DrawOptions::new());
        }

        let mut max_volume = Decimal::ZERO;
        let mut max_oi = Decimal::ZERO;
        let mut min_oi = Decimal::MAX;
        for c in candles.iter().rev().take(limit as usize) {
            if c.volume > max_volume {
                max_volume = c.volume;
            }
            let oi = open_interest_state
                .get(&c.open_time)
                .unwrap_or(Decimal::ZERO);
            if oi > max_oi {
                max_oi = oi;
            }
            if oi < min_oi && oi > Decimal::ZERO {
                min_oi = oi;
            }
        }

        self.dt.fill_rect(
            area.left as f32,
            (area.height - volume_height - 5) as f32,
            area.width as f32,
            (volume_height + 5) as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        let vh_dec = Decimal::from(volume_height);
        let oi_diff = max_oi - min_oi;
        if max_volume > Decimal::ZERO {
            for (i, candle) in candles.iter().rev().enumerate().take(limit as usize) {
                let x = area.width + area.left - (i as i32) * candle_width - 15;

                // Compute bar height proportional to volume
                let bar_height = ((candle.volume / max_volume) * vh_dec)
                    .to_i32()
                    .unwrap_or(0)
                    .max(1);

                let oi_height = if max_oi > Decimal::ZERO && !oi_diff.is_zero() {
                    (((open_interest_state
                        .get(&candle.open_time)
                        .unwrap_or(Decimal::ZERO)
                        - min_oi)
                        / oi_diff)
                        * vh_dec)
                        .to_i32()
                        .unwrap_or(0)
                } else {
                    0
                };

                let bar_top = (area.top + area.height) - bar_height;
                let bar_left = x - (body_width / 2);

                let vol_color: SolidSource = if candle.is_bullish() {
                    self.color_schema.bullish_candle.into()
                } else {
                    self.color_schema.bearish_candle.into()
                };

                let mut pb = PathBuilder::new();
                pb.rect(bar_left as f32, bar_top as f32, 3., bar_height as f32);
                let path = pb.finish();
                self.dt
                    .fill(&path, &Source::Solid(vol_color), &DrawOptions::new());

                if oi_height > 0 {
                    let oi_top = (area.top + area.height) - oi_height;
                    let mut pb = PathBuilder::new();
                    pb.rect((bar_left + 6) as f32, oi_top as f32, 3., oi_height as f32);
                    let path = pb.finish();
                    self.dt.fill(
                        &path,
                        &Source::Solid(self.color_schema.open_interest.into()),
                        &DrawOptions::new(),
                    );
                }
            }
        }

        // current price line
        let mut pb = PathBuilder::new();
        pb.move_to(area.left as f32, self.price_to_px(current_price) as f32);
        pb.line_to(
            (area.left + area.width) as f32 - 1_f32,
            self.price_to_px(current_price) as f32,
        );
        let path = pb.finish();

        self.dt.stroke(
            &path,
            &Source::Solid(self.color_schema.crosshair.into()),
            &StrokeStyle {
                width: 1.0,
                cap: LineCap::Round,
                join: LineJoin::Round,
                ..Default::default()
            },
            &DrawOptions::new(),
        );

        // scale
        let mut pb = PathBuilder::new();
        pb.rect(
            (area.left + area.width) as f32,
            area.top as f32,
            2.0,
            area.height as f32,
        );
        let path = pb.finish();

        self.dt.fill(
            &path,
            &Source::Solid(self.color_schema.border.into()),
            &DrawOptions::new(),
        );

        let scale_start = (self.center_price / scale_step).floor() * scale_step;
        let delta = scale_start / Decimal::from(100);
        let mut pos = scale_start;
        loop {
            let mut pb = PathBuilder::new();
            let start_px = self.price_to_px(pos) as f32;
            if start_px < 0_f32 {
                break;
            }
            pb.rect(
                (area.left + area.width) as f32,
                start_px,
                2.0,
                self.price_to_px(pos + delta) as f32 - start_px,
            );
            let path = pb.finish();

            self.dt.fill(
                &path,
                &Source::Solid(self.color_schema.scale_bar.into()),
                &DrawOptions::new(),
            );

            pos += delta * Decimal::from(2);
        }

        pos = scale_start;
        loop {
            let mut pb = PathBuilder::new();
            let start_px = self.price_to_px(pos) as f32;
            if start_px > (area.height + area.top) as f32 {
                break;
            }
            pb.rect(
                (area.left + area.width) as f32,
                start_px,
                2.0,
                start_px - self.price_to_px(pos - delta) as f32,
            );
            let path = pb.finish();

            self.dt.fill(
                &path,
                &Source::Solid(self.color_schema.scale_bar.into()),
                &DrawOptions::new(),
            );

            pos -= delta * Decimal::from(2);
        }

        // oi scale
        let mut pb = PathBuilder::new();
        pb.rect(
            (area.left + area.width) as f32,
            (area.top + area.height - volume_height - 5) as f32,
            2.0,
            volume_height as f32 + 5_f32,
        );
        let path = pb.finish();

        self.dt.fill(
            &path,
            &Source::Solid(self.color_schema.border.into()),
            &DrawOptions::new(),
        );

        if max_oi > Decimal::ZERO && !oi_diff.is_zero() {
            let oi_height = ((max_oi / Decimal::from(100) / oi_diff)
                * Decimal::from(volume_height))
            .to_i32()
            .unwrap_or(0)
            .min(volume_height);
            let oi_top = (area.top + area.height) - oi_height;
            let mut pb = PathBuilder::new();
            pb.rect(
                (area.left + area.width) as f32,
                oi_top as f32,
                2.,
                oi_height as f32,
            );
            let path = pb.finish();
            self.dt.fill(
                &path,
                &Source::Solid(self.color_schema.scale_bar.into()),
                &DrawOptions::new(),
            );
        }

        self.dt.fill_rect(
            area.left as f32,
            (area.top + area.height - self.layout.volume_height - 24) as f32,
            area.width as f32,
            20_f32,
            &Source::Solid(self.color_schema.status_bar_background.into()),
            &DrawOptions::new(),
        );

        self.dt.draw_text(
            &self.font,
            (16 * 72 / 96) as f32,
            interval.slug(),
            Point::new(
                (area.left + 8) as f32,
                (area.top + area.height - self.layout.volume_height - 10) as f32,
            ),
            &Source::Solid(self.color_schema.text_light.into()),
            &DrawOptions::new(),
        );

        self.dt.draw_text(
            &self.font,
            (16 * 72 / 96) as f32,
            &to_fixed_string(current_price.to_f64().unwrap(), 8),
            Point::new(
                (area.left + area.width - 55) as f32,
                (area.top + area.height - self.layout.volume_height - 10) as f32,
            ),
            &Source::Solid(self.color_schema.text_light.into()),
            &DrawOptions::new(),
        );
    }

    fn adjust_center(&mut self, price: Decimal) {
        if (price - self.center_price).abs() / self.tick_size * self.px_per_tick
            >= Decimal::from(self.layout.height / 4)
        {
            self.center_price = price;
            self.center_px = self.layout.center_px() as usize;
        }
    }

    /// Returns the frame to show: a copy of the rendered panels with the per-frame
    /// overlays (cursor line, lock tag, last log message) drawn on top. The overlays never
    /// touch `self.dt`, so panels that were not redrawn this frame stay clean.
    pub fn compose(
        &mut self,
        trader: &Trader,
        mouse_y: Option<i32>,
        ctrl: bool,
        shift: bool,
        recent_log: Option<&Log>,
    ) -> &[u32] {
        let mut frame = std::mem::replace(&mut self.frame, DrawTarget::new(0, 0));
        frame.get_data_mut().copy_from_slice(self.dt.get_data());
        self.draw_position(&mut frame, trader);
        if let Some(y) = mouse_y {
            self.draw_cursor(&mut frame, trader, y, ctrl, shift);
        }
        if ctrl {
            self.draw_lock_tag(&mut frame);
        }
        if let Some(log) = recent_log {
            self.draw_toast(&mut frame, log);
        }
        if self.show_help {
            self.draw_help(&mut frame);
        }
        self.frame = frame;
        self.frame.get_data()
    }

    /// The average entry line with its unrealised PnL, and a tag for each open order.
    /// Tags sit at the left edge of the chart, spread apart when orders are close
    /// together, with a line across the chart to the order's price on the axis.
    fn draw_position(&self, dt: &mut DrawTarget, trader: &Trader) {
        struct Tag {
            y: f32,
            text: String,
            color: Color,
            /// Stops: outlined tag and dashed line, like their line on the axis.
            stop: bool,
            /// Line colour across the chart.
            line: Color,
        }

        let cs = &self.color_schema;
        let area = self.layout.candles_area;
        let axis = self.layout.orders_area;
        let top = area.top as f32;
        let bottom = (area.top + area.height - self.layout.volume_height - 24) as f32;
        let mut tags = Vec::new();

        if let Some(entry) = trader.get_average_entry() {
            let pnl = trader.get_unrealized_pnl();
            let color = match pnl {
                Some(p) if p > Decimal::ZERO => cs.bid_bar,
                Some(p) if p < Decimal::ZERO => cs.ask_bar,
                _ => cs.crosshair,
            };
            let mut text = format!("ENTRY {}", format_price(entry, self.tick_size));
            if let Some(pnl) = pnl {
                text = format!("{}  {}", text, signed(pnl, 2));
                if let Some(ticks) = trader.get_unrealized_ticks() {
                    let with_ticks = format!("{}  {}t", text, signed(ticks, 0));
                    if self.text_width(&with_ticks, LABEL_FONT) <= area.width as f32 / 2_f32 {
                        text = with_ticks;
                    }
                }
            }
            tags.push(Tag {
                y: self.price_to_px(entry) as f32 + 0.5,
                text,
                color,
                stop: false,
                line: color,
            });
        }

        for order in trader.get_open_orders() {
            let color = match order.order_side {
                OrderSide::Buy => cs.bid_bar,
                OrderSide::Sell => cs.ask_bar,
            };
            tags.push(Tag {
                y: self.price_to_px(order.price) as f32 + 0.5,
                text: order_tag(order),
                color,
                stop: order.order_type == OrderType::Stop,
                line: color.with_alpha(110),
            });
        }

        let wanted: Vec<f32> = tags.iter().map(|t| t.y - LABEL_HEIGHT / 2_f32).collect();
        let tops = stack_labels(&wanted, LABEL_HEIGHT, top, bottom);
        let left = area.left as f32 + 4_f32;
        let line_end = (axis.left + axis.width / 2) as f32 - 1_f32;
        for (tag, label_top) in tags.iter().zip(tops) {
            let label_top = label_top.round();
            let width = (self.text_width(&tag.text, LABEL_FONT) + 10_f32).round();
            let right = left + width;
            let mid = label_top + LABEL_HEIGHT / 2_f32;

            // Off-screen prices keep their tag pinned at the edge, without a line.
            if tag.y >= top && tag.y < bottom {
                let mut pb = PathBuilder::new();
                pb.move_to(right, mid);
                if (mid - tag.y).abs() > 1_f32 {
                    // Moved off its line: step back to the price.
                    pb.line_to(right + 8_f32, tag.y);
                }
                pb.line_to(line_end, tag.y);
                dt.stroke(
                    &pb.finish(),
                    &Source::Solid(tag.line.into()),
                    &StrokeStyle {
                        width: 1.0,
                        cap: LineCap::Butt,
                        dash_array: if tag.stop { vec![3.0, 3.0] } else { Vec::new() },
                        ..Default::default()
                    },
                    &DrawOptions::new(),
                );
            }

            if tag.stop {
                self.draw_label(
                    dt,
                    &tag.text,
                    left,
                    label_top,
                    width,
                    cs.background,
                    tag.color,
                );
                let mut pb = PathBuilder::new();
                pb.rect(
                    left + 0.5,
                    label_top + 0.5,
                    width - 1_f32,
                    LABEL_HEIGHT - 1_f32,
                );
                dt.stroke(
                    &pb.finish(),
                    &Source::Solid(tag.color.into()),
                    &StrokeStyle {
                        width: 1.0,
                        ..Default::default()
                    },
                    &DrawOptions::new(),
                );
            } else {
                self.draw_label(
                    dt,
                    &tag.text,
                    left,
                    label_top,
                    width,
                    tag.color,
                    cs.background,
                );
            }
        }
    }

    fn draw_cursor(&self, dt: &mut DrawTarget, trader: &Trader, y: i32, ctrl: bool, shift: bool) {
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

    /// Key bindings panel over the middle of the window, toggled with `H`.
    fn draw_help(&self, dt: &mut DrawTarget) {
        let cs = &self.color_schema;
        let font = LABEL_FONT + 2_f32;
        let row = 18_f32;
        let pad = 14_f32;
        let col_gap = 18_f32;
        let title = "Keys  (H to close)";

        let key_width = KEY_BINDINGS
            .iter()
            .map(|(k, _)| self.text_width(k, font))
            .fold(0_f32, f32::max);
        let desc_width = KEY_BINDINGS
            .iter()
            .map(|(_, d)| self.text_width(d, font))
            .fold(self.text_width(title, font) - key_width - col_gap, f32::max);

        let width = (key_width + col_gap + desc_width + pad * 2_f32).round();
        let height = (row * (KEY_BINDINGS.len() as f32 + 1.5) + pad * 2_f32).round();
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
        for (key, desc) in KEY_BINDINGS {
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

    fn draw_lock_tag(&self, dt: &mut DrawTarget) {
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

    fn draw_toast(&self, dt: &mut DrawTarget, log: &Log) {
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
        let tag_text = format!("{} {}", tag, time);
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

    /// A filled label with the text centred in it.
    #[allow(clippy::too_many_arguments)]
    fn draw_label(
        &self,
        dt: &mut DrawTarget,
        text: &str,
        left: f32,
        top: f32,
        width: f32,
        fill: Color,
        text_color: Color,
    ) {
        dt.fill_rect(
            left,
            top,
            width,
            LABEL_HEIGHT,
            &Source::Solid(fill.into()),
            &DrawOptions::new(),
        );
        let text_width = self.text_width(text, LABEL_FONT);
        dt.draw_text(
            &self.font,
            LABEL_FONT,
            text,
            Point::new(
                left + ((width - text_width) / 2_f32).round(),
                top + LABEL_HEIGHT / 2_f32 + 4_f32,
            ),
            &Source::Solid(text_color.into()),
            &DrawOptions::new(),
        );
    }

    /// Width in pixels of `text` drawn with `draw_text` at `size`.
    fn text_width(&self, text: &str, size: f32) -> f32 {
        self.advances.width(text, size)
    }

    /// Shortens `text` with a trailing "..." so it fits in `max_width`.
    fn fit_text(&self, text: &str, size: f32, max_width: f32) -> String {
        if self.text_width(text, size) <= max_width {
            return text.to_string();
        }
        let mut chars: Vec<char> = text.chars().collect();
        while !chars.is_empty() {
            chars.pop();
            let candidate = format!("{}...", chars.iter().collect::<String>());
            if self.text_width(&candidate, size) <= max_width {
                return candidate;
            }
        }
        String::new()
    }

    fn scale_step(&self) -> Decimal {
        let visible_ticks = (Decimal::from(self.layout.candles_area.height) / self.px_per_tick)
            .to_f32()
            .unwrap();
        let mut m = 1_f32;
        while visible_ticks / m > 50_f32 {
            m *= 10_f32;
        }
        if visible_ticks / m > 20_f32 {
            m *= 5_f32;
        }
        if visible_ticks / m > 8_f32 {
            m *= 2_f32;
        }
        Decimal::from(m as i32) * self.tick_size
    }

    /// Re-resolves an `Auto` theme once a minute, so a session running past 06:00 or
    /// 20:00 switches schema without a restart.
    fn refresh_theme(&mut self) {
        let now = Timestamp::now();
        if now.seconds() / 60 == self.theme_checked.seconds() / 60 {
            return;
        }
        self.theme_checked = now;
        let resolved = self.theme.resolve_now();
        if resolved != self.resolved_theme {
            self.resolved_theme = resolved;
            self.color_schema = ColorSchema::for_theme(resolved);
            self.force_redraw = true;
        }
    }

    pub fn toggle_help(&mut self) {
        self.show_help = !self.show_help;
    }

    pub fn reset_volume_range(&mut self) {
        self.book_entry_range = Decimal::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(price: Decimal) -> i32 {
        price_to_px_raw(
            300,
            Decimal::from(100),
            Decimal::from_str("0.1").unwrap(),
            Decimal::from(1),
            price,
        )
    }

    #[test]
    fn price_to_px_normal() {
        assert_eq!(px(Decimal::from(99)), 310);
    }

    #[test]
    fn price_far_below_is_off_screen_down() {
        assert_eq!(px(Decimal::from_scientific("-1e20").unwrap()), PX_LIMIT);
    }

    #[test]
    fn price_far_above_is_off_screen_up() {
        assert_eq!(px(Decimal::from_scientific("1e20").unwrap()), -PX_LIMIT);
    }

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
    fn format_price_uses_tick_decimals() {
        assert_eq!(format_price(dec("100.26"), dec("0.10")), "100.3");
        assert_eq!(format_price(dec("100"), dec("0.01")), "100.00");
        assert_eq!(format_price(dec("12345.6"), dec("1")), "12346");
    }

    #[test]
    fn order_tag_shows_type_side_and_remaining_quantity() {
        use crate::models::OrderStatus;
        use crate::models::orders::tests::order;
        let mut o = order("1", OrderSide::Buy, OrderStatus::Pending, "0", false);
        o.quantity = dec("0.0120");
        assert_eq!(order_tag(&o), "LMT BUY 0.012");
        o.order_type = OrderType::Stop;
        o.order_side = OrderSide::Sell;
        o.executed_quantity = dec("0.002");
        assert_eq!(order_tag(&o), "STP SELL 0.01");
    }

    #[test]
    fn stack_labels_keeps_far_apart_labels_in_place() {
        assert_eq!(
            stack_labels(&[100.0, 10.0], 16.0, 0.0, 500.0),
            vec![100.0, 10.0]
        );
    }

    #[test]
    fn stack_labels_spreads_close_labels() {
        assert_eq!(
            stack_labels(&[100.0, 104.0, 98.0], 16.0, 0.0, 500.0),
            vec![114.0, 130.0, 98.0]
        );
    }

    #[test]
    fn stack_labels_stay_inside_bounds() {
        assert_eq!(
            stack_labels(&[-50.0, 495.0, 490.0], 16.0, 0.0, 500.0),
            vec![0.0, 484.0, 468.0]
        );
    }

    #[test]
    fn signed_always_has_a_sign() {
        assert_eq!(signed(dec("12.3"), 2), "+12.30");
        assert_eq!(signed(dec("-0.404"), 2), "-0.40");
        assert_eq!(signed(dec("-0.001"), 2), "+0.00");
    }
}
