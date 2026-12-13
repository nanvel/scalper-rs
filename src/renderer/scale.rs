use super::Renderer;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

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

const fn dec(num: u32, scale: u32) -> Decimal {
    Decimal::from_parts(num, 0, 0, false, scale)
}

const PX_PER_TICK_CHOICES: [Decimal; 17] = [
    dec(1, 2),
    dec(2, 2),
    dec(5, 2),
    dec(1, 1),
    dec(2, 1),
    dec(5, 1),
    dec(1, 0),
    dec(3, 0),
    dec(5, 0),
    dec(7, 0),
    dec(9, 0),
    dec(11, 0),
    dec(13, 0),
    dec(15, 0),
    dec(17, 0),
    dec(19, 0),
    dec(21, 0),
];

impl Renderer {
    pub fn scale_in(&mut self) {
        if let Some(pos) = PX_PER_TICK_CHOICES
            .iter()
            .position(|&x| x == self.px_per_tick)
            && pos > 0
        {
            self.px_per_tick = PX_PER_TICK_CHOICES[pos - 1];
            self.book_entry_range = Decimal::ZERO;
        }
    }

    pub fn scale_out(&mut self) {
        if let Some(pos) = PX_PER_TICK_CHOICES
            .iter()
            .position(|&x| x == self.px_per_tick)
            && pos + 1 < PX_PER_TICK_CHOICES.len()
        {
            self.px_per_tick = PX_PER_TICK_CHOICES[pos + 1];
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

    pub(super) fn adjust_center(&mut self, price: Decimal) {
        if (price - self.center_price).abs() / self.tick_size * self.px_per_tick
            >= Decimal::from(self.layout.height / 4)
        {
            self.center_price = price;
            self.center_px = self.layout.center_px() as usize;
        }
    }

    pub(super) fn scale_step(&self) -> Decimal {
        let visible_ticks = (Decimal::from(self.layout.candles_area.height) / self.px_per_tick)
            .to_f32()
            .unwrap_or_default();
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(price: Decimal) -> i32 {
        price_to_px_raw(
            300,
            Decimal::from(100),
            Decimal::new(1, 1),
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
}
