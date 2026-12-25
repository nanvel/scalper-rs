use super::candles::Candle;
use super::interval::Interval;
use super::timestamp::Timestamp;
use rust_decimal::Decimal;
use std::collections::BTreeMap;

struct Level {
    volume: Decimal,
    /// Open time of the candle that had already reached the level when it was set; only
    /// later candles can fire.
    skip_until: Option<Timestamp>,
}

/// One-shot alerts on the current candle's volume, at most one per interval.
#[derive(Default)]
pub struct VolumeAlerts {
    levels: BTreeMap<Interval, Level>,
    last_triggered: BTreeMap<Interval, Decimal>,
}

impl VolumeAlerts {
    /// Sets the interval's level, replacing the previous one and its triggered marker.
    pub fn set(&mut self, interval: Interval, volume: Decimal, current: &Candle) {
        let skip_until = (current.volume >= volume).then_some(current.open_time);
        self.levels.insert(interval, Level { volume, skip_until });
        self.last_triggered.remove(&interval);
    }

    /// Removes and returns the interval's level if the current candle reached it.
    pub fn scan(&mut self, interval: Interval, current: &Candle) -> Option<Decimal> {
        let level = self.levels.get(&interval)?;
        let skipped = level.skip_until.is_some_and(|t| current.open_time <= t);
        if skipped || current.volume < level.volume {
            return None;
        }
        let volume = self.levels.remove(&interval)?.volume;
        self.last_triggered.insert(interval, volume);
        Some(volume)
    }

    pub fn level(&self, interval: Interval) -> Option<Decimal> {
        self.levels.get(&interval).map(|l| l.volume)
    }

    pub fn last_triggered(&self, interval: Interval) -> Option<Decimal> {
        self.last_triggered.get(&interval).copied()
    }

    /// Clears the levels and markers of all intervals.
    pub fn clear(&mut self) {
        self.levels.clear();
        self.last_triggered.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candle(open_time_s: u64, volume: i64) -> Candle {
        Candle {
            open_time: Timestamp::from_seconds(open_time_s),
            open: Decimal::ONE,
            high: Decimal::ONE,
            low: Decimal::ONE,
            close: Decimal::ONE,
            volume: Decimal::from(volume),
            taker_buy_volume: Decimal::ZERO,
        }
    }

    fn vol(volume: i64) -> Decimal {
        Decimal::from(volume)
    }

    #[test]
    fn fires_once_at_the_level() {
        let mut alerts = VolumeAlerts::default();
        alerts.set(Interval::M1, vol(100), &candle(60, 50));
        assert_eq!(alerts.level(Interval::M1), Some(vol(100)));

        assert_eq!(alerts.scan(Interval::M1, &candle(60, 99)), None);
        assert_eq!(alerts.scan(Interval::M1, &candle(60, 100)), Some(vol(100)));
        assert_eq!(alerts.scan(Interval::M1, &candle(60, 150)), None);
        assert_eq!(alerts.level(Interval::M1), None);
        assert_eq!(alerts.last_triggered(Interval::M1), Some(vol(100)));
    }

    #[test]
    fn levels_are_separate_per_interval() {
        let mut alerts = VolumeAlerts::default();
        alerts.set(Interval::M1, vol(100), &candle(300, 50));
        alerts.set(Interval::M5, vol(500), &candle(300, 50));

        assert_eq!(alerts.scan(Interval::M1, &candle(300, 200)), Some(vol(100)));
        assert_eq!(alerts.level(Interval::M5), Some(vol(500)));
        assert_eq!(alerts.last_triggered(Interval::M5), None);
    }

    #[test]
    fn already_exceeded_waits_for_a_later_candle() {
        let mut alerts = VolumeAlerts::default();
        alerts.set(Interval::M1, vol(100), &candle(60, 100));

        assert_eq!(alerts.scan(Interval::M1, &candle(60, 200)), None);
        assert_eq!(alerts.scan(Interval::M1, &candle(0, 200)), None);
        assert_eq!(alerts.scan(Interval::M1, &candle(120, 100)), Some(vol(100)));
    }

    #[test]
    fn new_level_replaces_the_old_one_and_the_marker() {
        let mut alerts = VolumeAlerts::default();
        alerts.set(Interval::M1, vol(100), &candle(60, 50));
        alerts.scan(Interval::M1, &candle(60, 100));

        alerts.set(Interval::M1, vol(200), &candle(60, 100));
        assert_eq!(alerts.last_triggered(Interval::M1), None);
        alerts.set(Interval::M1, vol(300), &candle(60, 100));
        assert_eq!(alerts.level(Interval::M1), Some(vol(300)));
        assert_eq!(alerts.scan(Interval::M1, &candle(60, 250)), None);
    }

    #[test]
    fn clear_drops_all_intervals() {
        let mut alerts = VolumeAlerts::default();
        alerts.set(Interval::M1, vol(100), &candle(300, 50));
        alerts.scan(Interval::M1, &candle(300, 100));
        alerts.set(Interval::M5, vol(500), &candle(300, 50));

        alerts.clear();
        for interval in [Interval::M1, Interval::M5] {
            assert_eq!(alerts.level(interval), None);
            assert_eq!(alerts.last_triggered(interval), None);
        }
    }
}
