use super::Renderer;
use super::text::signed;
use crate::models::{Color, Status};
use crate::trader::Trader;
use chrono::Utc;
use raqote::{DrawOptions, Point, Source};
use rust_decimal::Decimal;

/// A run of status bar text in one colour.
type Span = (String, Color);

/// Font size of the status bar text.
const STATUS_FONT: f32 = 13.0;

impl Renderer {
    pub(super) fn draw_status(&mut self, status: &Status, trader: &Trader) {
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
}
