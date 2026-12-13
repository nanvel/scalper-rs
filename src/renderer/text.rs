use super::Renderer;
use crate::models::Color;
use font_kit::font::Font;
use raqote::{DrawOptions, DrawTarget, Point, Source};
use rust_decimal::Decimal;

/// Font size used by the small overlay labels.
pub(super) const LABEL_FONT: f32 = (14 * 72 / 96) as f32;
pub(super) const LABEL_HEIGHT: f32 = 16.0;

/// Formats a price with as many decimals as the tick size has.
pub(crate) fn format_price(price: Decimal, tick_size: Decimal) -> String {
    let dp = tick_size.normalize().scale();
    format!("{:.*}", dp as usize, price.round_dp(dp))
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
pub(super) fn signed(value: Decimal, dp: u32) -> String {
    let value = value.round_dp(dp);
    let sign = if value.is_sign_negative() && !value.is_zero() {
        "-"
    } else {
        "+"
    };
    format!("{}{:.*}", sign, dp as usize, value.abs())
}

/// Horizontal advance of each printable ASCII character, in font units per em.
/// Measuring text through the font on every frame is too slow for the per-frame overlays.
pub(super) struct GlyphAdvances {
    ascii: [f32; 95],
    fallback: f32,
}

impl GlyphAdvances {
    pub(super) fn new(font: &Font) -> Self {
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

impl Renderer {
    /// A filled label with the text centred in it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_label(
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
    pub(super) fn text_width(&self, text: &str, size: f32) -> f32 {
        self.advances.width(text, size)
    }

    /// Shortens `text` with a trailing "..." so it fits in `max_width`.
    pub(super) fn fit_text(&self, text: &str, size: f32, max_width: f32) -> String {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::prelude::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    #[test]
    fn format_price_uses_tick_decimals() {
        assert_eq!(format_price(dec("100.26"), dec("0.10")), "100.3");
        assert_eq!(format_price(dec("100"), dec("0.01")), "100.00");
        assert_eq!(format_price(dec("12345.6"), dec("1")), "12346");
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
