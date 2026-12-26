//! Draws the window. `render` redraws each panel into `dt` when its data changed;
//! `compose` copies that into the frame and adds the per-frame overlays on top.
//!
//! One `Renderer`, with its `impl` split by area:
//! `candles`, `order_book`, `order_flow` (panels), `orders` (price axis, position tags),
//! `status` (status bar), `overlays` (cursor, lock tag, toast, help), `scale` (price <-> pixel,
//! zoom), `volume_scale` (volume <-> pixel) and `text` (glyph widths, labels, formatting).

mod candles;
mod order_book;
mod order_flow;
mod orders;
mod overlays;
mod scale;
mod status;
mod text;
mod volume_scale;

use crate::models::{
    Alerts, ColorSchema, Interval, Layout, Log, SharedState, Status, Theme, Timestamp, VolumeAlerts,
};
use crate::trader::Trader;
use font_kit::font::Font;
use raqote::DrawTarget;
use rust_decimal::Decimal;
use text::GlyphAdvances;
use volume_scale::VolumeScale;

/// What is under the cursor when it clicks.
#[derive(Debug, Clone, Copy)]
pub struct ClickTarget {
    pub price: Decimal,
    /// Set only in the volume pane; zero there until candles load.
    pub volume: Option<Decimal>,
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
    /// As of the last drawn volume bars; empty while there are no candles.
    volume_scale: VolumeScale,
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
            volume_scale: VolumeScale::default(),
            color_schema: ColorSchema::for_theme(resolved_theme),
            theme,
            resolved_theme,
            theme_checked: Timestamp::now(),
            show_help: false,
            candles_updated: Timestamp::from(0),
            order_book_updated: Timestamp::from(0),
            order_flow_updated: Timestamp::from(0),
            force_redraw: true,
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

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        shared_state: &SharedState,
        trader: &Trader,
        status: Status,
        interval: Interval,
        alerts: &Alerts,
        volume_alerts: &VolumeAlerts,
        locked: bool,
        force_redraw: bool,
    ) {
        if force_redraw {
            self.force_redraw = true;
        }
        self.refresh_theme();

        let price;
        if let Some(last_candle) = shared_state.candles.read().last() {
            price = last_candle.close;
        } else {
            self.volume_scale = VolumeScale::default();
            return;
        }
        if self.center_price == Decimal::ZERO {
            self.center_price = price;
        }
        if !locked {
            self.adjust_center(price);
        }

        let candles_updated = shared_state.candles.read().updated;
        let order_book_updated = shared_state.order_book.read().updated;
        let order_flow_updated = shared_state.order_flow.read().updated;

        let scale_step = self.scale_step();

        if self.candles_updated != candles_updated || self.force_redraw {
            self.draw_orders(trader, price, scale_step, alerts);
            self.draw_candles(
                &shared_state.candles.read(),
                &shared_state.open_interest.read(),
                scale_step,
                &interval,
                volume_alerts,
            );
            self.candles_updated = candles_updated;
        }

        if self.order_book_updated != order_book_updated || self.force_redraw {
            self.draw_order_book(&shared_state.order_book.read());
            self.order_book_updated = order_book_updated;
        }

        if self.order_flow_updated != order_flow_updated || self.force_redraw {
            self.draw_order_flow(&shared_state.order_flow.read());
            self.order_flow_updated = order_flow_updated;
        }

        self.draw_status(&status, trader);

        self.force_redraw = false;
    }

    /// Returns the frame to show: a copy of the rendered panels with the per-frame
    /// overlays (cursor line, lock tag, last log message) drawn on top. The overlays never
    /// touch `self.dt`, so panels that were not redrawn this frame stay clean.
    pub fn compose(
        &mut self,
        trader: &Trader,
        mouse: Option<(i32, i32)>,
        ctrl: bool,
        shift: bool,
        recent_log: Option<&Log>,
    ) -> &[u32] {
        let mut frame = std::mem::replace(&mut self.frame, DrawTarget::new(0, 0));
        frame.get_data_mut().copy_from_slice(self.dt.get_data());
        self.draw_position(&mut frame, trader);
        if let Some((x, y)) = mouse {
            self.draw_candle_cursor(&mut frame, x, y);
            self.draw_cursor(&mut frame, trader, y, ctrl, shift);
            if shift && !ctrl {
                self.draw_volume_cursor(&mut frame, x, y);
            }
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

    pub fn click_target(&self, x: i32, y: i32) -> ClickTarget {
        ClickTarget {
            price: self.px_to_price(y),
            volume: self
                .layout
                .volume_px(x, y)
                .map(|px| self.volume_scale.px_to_volume(px)),
        }
    }

    pub fn toggle_help(&mut self) {
        self.show_help = !self.show_help;
    }

    pub fn close_help(&mut self) {
        self.show_help = false;
    }

    pub fn reset_volume_range(&mut self) {
        self.book_entry_range = Decimal::ZERO;
    }
}
