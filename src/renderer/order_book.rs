use super::Renderer;
use crate::models::{Color, OrderBookState};
use raqote::{DrawOptions, Source};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::collections::BTreeMap;

impl Renderer {
    pub(super) fn draw_order_book(&mut self, order_book_state: &OrderBookState) {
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

        let bid_buckets = self.price_buckets(&order_book_state.bids, area.height);
        let ask_buckets = self.price_buckets(&order_book_state.asks, area.height);

        let Some(max_val) = self.depth_range(&bid_buckets, &ask_buckets) else {
            return;
        };

        let bid_color = self.color_schema.bid_bar;
        let ask_color = self.color_schema.ask_bar;
        self.fill_depth_bars(&bid_buckets, max_val, max_width, left, area.top, bid_color);
        self.fill_depth_bars(&ask_buckets, max_val, max_width, left, area.top, ask_color);
    }

    /// Sums the quantity at each price into the pixel row the price falls on, for a
    /// panel `height` pixels tall. Prices off the panel are skipped.
    pub(super) fn price_buckets(
        &self,
        levels: &BTreeMap<Decimal, Decimal>,
        height: i32,
    ) -> Vec<Decimal> {
        let mut buckets: Vec<Decimal> = vec![Decimal::ZERO; height as usize];
        for (price, quantity) in levels.iter() {
            let price_diff = (self.center_price - *price) / self.tick_size;
            let px_offset = (price_diff * self.px_per_tick).to_i32().unwrap_or(0);
            let y = self.center_px as i32 + px_offset;
            if y < 0 || y >= height {
                continue;
            }
            buckets[y as usize] += *quantity;
        }
        buckets
    }

    /// The quantity a full-width bar stands for: the largest bucket on either side, never
    /// shrinking until the range is reset. `None` when there is nothing to draw.
    pub(super) fn depth_range(&mut self, a: &[Decimal], b: &[Decimal]) -> Option<Decimal> {
        let max_val = a
            .iter()
            .cloned()
            .max()
            .unwrap_or(Decimal::ZERO)
            .max(b.iter().cloned().max().unwrap_or(Decimal::ZERO))
            .max(self.book_entry_range);
        if max_val.is_zero() {
            return None;
        }
        self.book_entry_range = max_val;
        Some(max_val)
    }

    /// One horizontal bar per non-empty bucket, sized to the tick height when zoomed in.
    pub(super) fn fill_depth_bars(
        &mut self,
        buckets: &[Decimal],
        max_val: Decimal,
        max_width: Decimal,
        left: f32,
        top: i32,
        color: Color,
    ) {
        for (i, val) in buckets.iter().enumerate() {
            if val.is_zero() {
                continue;
            }

            let width = (val / max_val * max_width).to_f32().unwrap_or(0.0);
            let y = i as f32 + top as f32;

            if self.px_per_tick == Decimal::from(3) {
                self.dt.fill_rect(
                    left,
                    y - 1.0,
                    width,
                    3.0,
                    &Source::Solid(color.into()),
                    &DrawOptions::new(),
                );
            } else if self.px_per_tick >= Decimal::from(5) {
                self.dt.fill_rect(
                    left,
                    y - (self.px_per_tick.to_f32().unwrap_or_default() / 2.0).floor(),
                    width,
                    self.px_per_tick.to_f32().unwrap_or_default() - 2.0,
                    &Source::Solid(color.into()),
                    &DrawOptions::new(),
                );
            } else {
                self.dt.fill_rect(
                    left,
                    y,
                    width,
                    1.0,
                    &Source::Solid(color.into()),
                    &DrawOptions::new(),
                );
            }
        }
    }
}
