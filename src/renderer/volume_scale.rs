use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

/// The tallest bar or the alert level sits at this share of the pane (0.8), leaving room to
/// click above it.
const FILL: Decimal = Decimal::from_parts(8, 0, 0, false, 1);

/// Converts volume to a height in the volume pane and back. Bars, the alert level, the
/// cursor preview and clicks share it, so an alert is set at the volume previewed.
#[derive(Default)]
pub(super) struct VolumeScale {
    /// Volume at the top of the pane.
    top: Decimal,
    height: i32,
}

impl VolumeScale {
    pub(super) fn new(max_volume: Decimal, level: Option<Decimal>, height: i32) -> Self {
        Self {
            top: max_volume.max(level.unwrap_or_default()) / FILL,
            height,
        }
    }

    /// Height above the bottom of the pane; more than the pane's height when out of scale.
    pub(super) fn volume_to_px(&self, volume: Decimal) -> i32 {
        if self.top <= Decimal::ZERO {
            return 0;
        }
        (volume / self.top * Decimal::from(self.height))
            .to_i32()
            .unwrap_or(i32::MAX)
    }

    /// Volume at `px` above the bottom of the pane, rounded to 3 significant digits.
    pub(super) fn px_to_volume(&self, px: i32) -> Decimal {
        if self.height <= 0 {
            return Decimal::ZERO;
        }
        (self.top * Decimal::from(px) / Decimal::from(self.height))
            .round_sf(3)
            .unwrap_or_default()
            .normalize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::orders::tests::dec;

    #[test]
    fn tallest_bar_takes_80_percent() {
        let scale = VolumeScale::new(dec("100"), None, 80);
        assert_eq!(scale.volume_to_px(dec("100")), 64);
        assert_eq!(scale.px_to_volume(64), dec("100"));
        assert_eq!(scale.px_to_volume(80), dec("125"));
    }

    #[test]
    fn high_level_stretches_the_scale() {
        let scale = VolumeScale::new(dec("100"), Some(dec("200")), 80);
        assert_eq!(scale.volume_to_px(dec("200")), 64);
        assert_eq!(scale.px_to_volume(80), dec("250"));
    }

    #[test]
    fn level_can_be_raised_again() {
        let mut level = dec("100");
        for _ in 0..3 {
            let raised = VolumeScale::new(dec("100"), Some(level), 80).px_to_volume(80);
            assert!(raised > level);
            level = raised;
        }
    }

    #[test]
    fn small_volumes_keep_their_digits() {
        let scale = VolumeScale::new(dec("0.00123"), None, 80);
        assert_eq!(scale.px_to_volume(64), dec("0.00123"));
    }

    #[test]
    fn volumes_are_rounded_to_three_digits_for_display() {
        let scale = VolumeScale::new(dec("1234567"), None, 80);
        assert_eq!(scale.px_to_volume(64).to_string(), "1230000");
        let scale = VolumeScale::new(dec("100"), None, 80);
        assert_eq!(scale.px_to_volume(64).to_string(), "100");
    }

    #[test]
    fn empty_scale_maps_to_zero() {
        let scale = VolumeScale::default();
        assert_eq!(scale.px_to_volume(40), Decimal::ZERO);
        assert_eq!(scale.volume_to_px(dec("10")), 0);
    }
}
