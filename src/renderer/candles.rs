use super::Renderer;
use super::overlays::stroke_hline;
use super::text::LABEL_FONT;
use super::volume_scale::VolumeScale;
use crate::models::{Area, Candle, CandlesState, Color, Interval, OpenInterestState, VolumeAlerts};
use f64_fixed::to_fixed_string;
use raqote::{
    DrawOptions, DrawTarget, LineCap, LineJoin, PathBuilder, Point, SolidSource, Source,
    StrokeStyle,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

const CANDLE_WIDTH: i32 = 15;
const BODY_WIDTH: i32 = 11;
/// Widths of the volume and open interest bars, side by side under each candle.
const VOLUME_BAR_WIDTH: i32 = 5;
const OI_BAR_WIDTH: i32 = 2;
/// Distance from the volume bar's left edge to the open interest bar's. The gap between them
/// holds the vertical crosshair line.
const OI_BAR_OFFSET: i32 = 7;
/// Length of the triggered volume alert line: about the last two candles.
const TRIGGERED_LINE_WIDTH: f32 = 30.0;

/// Volume and open interest extremes over the visible candles, used to scale the bars.
struct VolumeRange {
    max_volume: Decimal,
    max_oi: Decimal,
    min_oi: Decimal,
}

impl VolumeRange {
    fn new(candles: &[Candle], open_interest_state: &OpenInterestState, limit: i32) -> Self {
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
        Self {
            max_volume,
            max_oi,
            min_oi,
        }
    }

    fn oi_diff(&self) -> Decimal {
        self.max_oi - self.min_oi
    }

    /// Whether open interest varies enough over the visible candles to be drawn.
    fn has_oi(&self) -> bool {
        self.max_oi > Decimal::ZERO && !self.oi_diff().is_zero()
    }
}

/// X of the `i`-th candle from the right edge of the candles area.
fn candle_x(area: Area, i: i32) -> i32 {
    area.left + area.width - i * CANDLE_WIDTH - 15
}

/// X of the candle nearest to `x`, or `None` outside the candles area.
pub(super) fn nearest_candle_x(area: Area, x: i32) -> Option<i32> {
    if !(area.left..area.left + area.width).contains(&x) {
        return None;
    }
    let last = (area.width / CANDLE_WIDTH - 1).max(0);
    let i = (candle_x(area, 0) + CANDLE_WIDTH / 2 - x).div_euclid(CANDLE_WIDTH);
    Some(candle_x(area, i.clamp(0, last)))
}

impl Renderer {
    pub(super) fn draw_candles(
        &mut self,
        candles_state: &CandlesState,
        open_interest_state: &OpenInterestState,
        scale_step: Decimal,
        interval: &Interval,
        volume_alerts: &VolumeAlerts,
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
        let Some(current_price) = candles.last().map(|c| c.close) else {
            return;
        };
        let limit = area.width / CANDLE_WIDTH;

        self.draw_candle_bodies(&candles, limit);
        let range = VolumeRange::new(&candles, open_interest_state, limit);
        let level = volume_alerts.level(*interval);
        self.volume_scale = VolumeScale::new(range.max_volume, level, self.layout.volume_height);
        self.draw_volume_bars(&candles, open_interest_state, &range, limit);
        self.draw_volume_alerts(level, volume_alerts.last_triggered(*interval));
        self.draw_candles_price_line(current_price);
        self.draw_price_scale(scale_step);
        self.draw_oi_scale(&range);
        self.draw_interval_strip(interval, current_price);
    }

    fn candle_color(&self, candle: &Candle) -> SolidSource {
        if candle.is_bullish() {
            self.color_schema.bullish_candle.into()
        } else {
            self.color_schema.bearish_candle.into()
        }
    }

    /// Wicks and open-close bodies, newest on the right.
    fn draw_candle_bodies(&mut self, candles: &[Candle], limit: i32) {
        for (i, candle) in candles.iter().rev().enumerate().take(limit as usize) {
            let x = candle_x(self.layout.candles_area, i as i32);

            let open_y = self.price_to_px(candle.open);
            let close_y = self.price_to_px(candle.close);
            let high_y = self.price_to_px(candle.high);
            let low_y = self.price_to_px(candle.low);

            let color = self.candle_color(candle);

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
                (x - BODY_WIDTH / 2) as f32,
                body_top as f32,
                BODY_WIDTH as f32,
                body_height as f32,
            );
            let path = pb.finish();

            self.dt
                .fill(&path, &Source::Solid(color), &DrawOptions::new());
        }
    }

    /// Volume and open interest bars along the bottom of the candles area. The volume bar is
    /// dim up to the total, and solid up to the taker buy/sell imbalance, on the same scale;
    /// green when taker buys lead, red when taker sells do.
    fn draw_volume_bars(
        &mut self,
        candles: &[Candle],
        open_interest_state: &OpenInterestState,
        range: &VolumeRange,
        limit: i32,
    ) {
        let area = self.layout.candles_area;
        let volume_height = self.layout.volume_height;

        self.dt.fill_rect(
            area.left as f32,
            (area.height - volume_height - 5) as f32,
            area.width as f32,
            (volume_height + 5) as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        let vh_dec = Decimal::from(volume_height);
        let oi_diff = range.oi_diff();
        if range.max_volume > Decimal::ZERO {
            for (i, candle) in candles.iter().rev().enumerate().take(limit as usize) {
                let x = candle_x(self.layout.candles_area, i as i32);

                let oi_height = if range.has_oi() {
                    (((open_interest_state
                        .get(&candle.open_time)
                        .unwrap_or(Decimal::ZERO)
                        - range.min_oi)
                        / oi_diff)
                        * vh_dec)
                        .to_i32()
                        .unwrap_or(0)
                } else {
                    0
                };

                let bar_left = x - (BODY_WIDTH / 2);
                let imbalance = candle.taker_imbalance();
                let (total_color, imbalance_color) = if imbalance >= Decimal::ZERO {
                    (
                        self.color_schema.volume_buy,
                        self.color_schema.bullish_candle,
                    )
                } else {
                    (
                        self.color_schema.volume_sell,
                        self.color_schema.bearish_candle,
                    )
                };
                let total_height = self.volume_scale.volume_to_px(candle.volume).max(1);
                let imbalance_height = self.volume_scale.volume_to_px(imbalance.abs());
                self.draw_volume_bar(bar_left, VOLUME_BAR_WIDTH, total_height, total_color);
                if imbalance_height > 0 {
                    self.draw_volume_bar(
                        bar_left,
                        VOLUME_BAR_WIDTH,
                        imbalance_height,
                        imbalance_color,
                    );
                }

                if oi_height > 0 {
                    self.draw_volume_bar(
                        bar_left + OI_BAR_OFFSET,
                        OI_BAR_WIDTH,
                        oi_height,
                        self.color_schema.open_interest,
                    );
                }
            }
        }
    }

    /// The volume alert level with its volume, across the volume pane, and the last triggered
    /// level as a short thick line at the right edge. The label is on the left, clear of the
    /// current candle.
    fn draw_volume_alerts(&mut self, level: Option<Decimal>, last_triggered: Option<Decimal>) {
        let area = self.layout.candles_area;
        let left = area.left as f32;
        let right = (area.left + area.width) as f32;
        let color = self.color_schema.alert;
        let mut dt = std::mem::replace(&mut self.dt, DrawTarget::new(0, 0));

        if let Some(volume) = last_triggered {
            let px = self.volume_scale.volume_to_px(volume);
            if px <= self.layout.volume_height {
                let y = (area.top + area.height - px) as f32;
                stroke_hline(&mut dt, right - TRIGGERED_LINE_WIDTH, right, y, color, 2.0);
            }
        }
        if let Some(volume) = level {
            let px = self.volume_scale.volume_to_px(volume);
            let y = (area.top + area.height - px) as f32 + 0.5;
            stroke_hline(&mut dt, left, right, y, color, 1.0);
            let text = volume.to_string();
            let width = self.text_width(&text, LABEL_FONT) + 10_f32;
            self.draw_volume_label(&mut dt, &text, left + 2_f32, width, y);
        }
        self.dt = dt;
    }

    /// One bar standing on the bottom of the candles area.
    fn draw_volume_bar(&mut self, left: i32, width: i32, height: i32, color: Color) {
        let area = self.layout.candles_area;
        self.dt.fill_rect(
            left as f32,
            (area.top + area.height - height) as f32,
            width as f32,
            height as f32,
            &Source::Solid(color.into()),
            &DrawOptions::new(),
        );
    }

    /// Full-width line at the last close.
    fn draw_candles_price_line(&mut self, current_price: Decimal) {
        let area = self.layout.candles_area;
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
    }

    /// The thin bar on the right edge of the candles area, striped every 1% of price.
    fn draw_price_scale(&mut self, scale_step: Decimal) {
        let area = self.layout.candles_area;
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
    }

    /// The bar next to the volume panel; its filled part is 1% of open interest.
    fn draw_oi_scale(&mut self, range: &VolumeRange) {
        let area = self.layout.candles_area;
        let volume_height = self.layout.volume_height;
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

        if range.has_oi() {
            let oi_height = ((range.max_oi / Decimal::from(100) / range.oi_diff())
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
    }

    /// The strip above the volume panel: interval on the left, last price on the right.
    fn draw_interval_strip(&mut self, interval: &Interval, current_price: Decimal) {
        let area = self.layout.candles_area;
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
            &to_fixed_string(current_price.to_f64().unwrap_or_default(), 8),
            Point::new(
                (area.left + area.width - 55) as f32,
                (area.top + area.height - self.layout.volume_height - 10) as f32,
            ),
            &Source::Solid(self.color_schema.text_light.into()),
            &DrawOptions::new(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Area = Area {
        left: 0,
        top: 0,
        width: 550,
        height: 576,
    };

    #[test]
    fn nearest_candle_covers_the_whole_slot() {
        for i in 0..AREA.width / CANDLE_WIDTH {
            let center = candle_x(AREA, i);
            for dx in -7..=7 {
                if center + dx >= AREA.left {
                    assert_eq!(nearest_candle_x(AREA, center + dx), Some(center));
                }
            }
        }
    }

    #[test]
    fn nearest_candle_stays_on_visible_candles() {
        assert_eq!(nearest_candle_x(AREA, 549), Some(candle_x(AREA, 0)));
        assert_eq!(nearest_candle_x(AREA, 0), Some(candle_x(AREA, 35)));
        assert_eq!(nearest_candle_x(AREA, 550), None);
        assert_eq!(nearest_candle_x(AREA, -1), None);
    }
}
