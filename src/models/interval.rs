use super::timestamp::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Interval {
    M1,
    M5,
    M15,
    H1,
}

impl Interval {
    pub fn minutes(&self) -> u32 {
        match self {
            Interval::M1 => 1,
            Interval::M5 => 5,
            Interval::M15 => 15,
            Interval::H1 => 60,
        }
    }

    pub fn seconds(&self) -> u32 {
        self.minutes() * 60
    }

    /// Time between the vertical dividers on the chart.
    fn divider_minutes(&self) -> u32 {
        match self {
            Interval::M1 => 5,
            Interval::M5 => 20,
            Interval::M15 => 60,
            Interval::H1 => 4 * 60,
        }
    }

    /// Whether a candle opening at `open_time` is the first after a divider (UTC aligned).
    pub fn starts_group(&self, open_time: Timestamp) -> bool {
        open_time
            .seconds()
            .is_multiple_of(u64::from(self.divider_minutes()) * 60)
    }

    pub fn slug(&self) -> &'static str {
        match self {
            Interval::M1 => "1M",
            Interval::M5 => "5M",
            Interval::M15 => "15M",
            Interval::H1 => "1H",
        }
    }

    pub fn up(&self) -> Interval {
        match self {
            Interval::M1 => Interval::M5,
            Interval::M5 => Interval::M15,
            Interval::M15 => Interval::H1,
            Interval::H1 => Interval::H1,
        }
    }

    pub fn down(&self) -> Interval {
        match self {
            Interval::H1 => Interval::M15,
            Interval::M15 => Interval::M5,
            Interval::M5 => Interval::M1,
            Interval::M1 => Interval::M1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Interval;
    use crate::models::Timestamp;

    #[test]
    fn compare_intervals() {
        let a = Interval::M5;
        let b = Interval::M15;
        assert!(a < b);
        assert_eq!(Interval::M1.up(), Interval::M5);
    }

    #[test]
    fn dividers_start_groups_of_candles() {
        let hour = 3600;
        for (interval, period) in [
            (Interval::M1, 5 * 60),
            (Interval::M5, 20 * 60),
            (Interval::M15, hour),
            (Interval::H1, 4 * hour),
        ] {
            let day = 20_000 * 24 * hour;
            let step = interval.seconds() as u64;
            let starts: Vec<u64> = (0..2 * period / step)
                .map(|i| i * step)
                .filter(|s| interval.starts_group(Timestamp::from_seconds(day + s)))
                .collect();
            assert_eq!(starts, [0, period], "{}", interval.slug());
        }
    }
}
