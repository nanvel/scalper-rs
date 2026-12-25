use super::interval::Interval;
use super::timestamp::Timestamp;
use parking_lot::RwLock;
use rust_decimal::Decimal;
use rust_decimal::prelude::Zero;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Candle {
    pub open_time: Timestamp,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    pub volume: Decimal,
    /// The part of `volume` where the buyer was the taker (the seller was the maker).
    pub taker_buy_volume: Decimal,
}

impl Candle {
    pub fn is_bullish(&self) -> bool {
        self.close > self.open
    }

    /// Taker buy minus taker sell volume: positive when buyers were the aggressors.
    pub fn taker_imbalance(&self) -> Decimal {
        self.taker_buy_volume * Decimal::TWO - self.volume
    }
}

pub struct CandlesState {
    data: Box<[Option<Candle>]>,
    head: usize,
    size: usize,
    capacity: usize,
    pub interval: Interval,
    pub online: bool,
    pub updated: Timestamp,
}

/// Circular buffer for candles
impl CandlesState {
    pub fn new(capacity: usize, interval: Interval) -> Self {
        Self {
            data: vec![None; capacity].into_boxed_slice(),
            head: 0,
            size: 0,
            capacity,
            interval,
            online: false,
            updated: Timestamp::now(),
        }
    }

    pub fn push(&mut self, candle: Candle) {
        if let Some(last_candle) = self.last()
            && last_candle.open_time == candle.open_time
        {
            // Update existing candle
            let index = (self.head + self.capacity - 1) % self.capacity;
            self.data[index] = Some(candle);
            return;
        }

        // Add new candle
        self.data[self.head] = Some(candle);
        self.head = (self.head + 1) % self.capacity;
        if self.size < self.capacity {
            self.size += 1;
        }
    }

    pub fn to_vec(&self) -> Vec<Candle> {
        let mut result = Vec::with_capacity(self.size);
        for i in 0..self.size {
            let index = (self.head + self.capacity - self.size + i) % self.capacity;
            if let Some(candle) = &self.data[index] {
                result.push(*candle);
            }
        }
        result
    }

    pub fn last(&self) -> Option<Candle> {
        if self.size == 0 {
            return None;
        }
        let index = (self.head + self.capacity - 1) % self.capacity;
        self.data[index]
    }

    pub fn clear(&mut self, interval: Interval) {
        self.data = vec![None; self.capacity].into_boxed_slice();
        self.head = 0;
        self.size = 0;
        self.interval = interval;
        self.online = false;
        self.updated = Timestamp::now();
    }

    /// Replaces the buffer with fetched history for `interval`.
    /// Returns `false` and changes nothing if the interval was switched again in the meantime.
    /// Keeps the live candle if it is newer than the history, and keeps `online` as it was.
    pub fn replace_history(&mut self, interval: Interval, history: Vec<Candle>) -> bool {
        if interval != self.interval {
            return false;
        }
        let live = self.last();
        let history_end = history.last().map(|c| c.open_time);
        let online = self.online;
        self.clear(interval);
        self.online = online;
        for candle in history {
            self.push(candle);
        }
        if let Some(live) = live
            && history_end.is_none_or(|end| live.open_time >= end)
        {
            self.push(live);
        }
        true
    }

    pub fn to_candle(&self, interval: &Interval) -> Option<Candle> {
        if let Some(last_candle) = self.last() {
            let mut open = last_candle.open;
            let mut high: Decimal = last_candle.high;
            let mut low: Decimal = last_candle.low;
            let mut volume: Decimal = Decimal::zero();
            let mut taker_buy_volume: Decimal = Decimal::zero();
            let open_time = Timestamp::from_seconds(
                last_candle.open_time.seconds() / interval.seconds() as u64
                    * interval.seconds() as u64,
            );

            for c in self.to_vec().iter().rev() {
                if c.open_time < open_time {
                    break;
                }
                if c.high > high {
                    high = c.high;
                }
                if c.low < low {
                    low = c.low;
                }
                volume += c.volume;
                taker_buy_volume += c.taker_buy_volume;
                open = c.open;
            }

            Some(Candle {
                open_time,
                open,
                high,
                low,
                close: last_candle.close,
                volume,
                taker_buy_volume,
            })
        } else {
            None
        }
    }
}

pub type SharedCandlesState = Arc<RwLock<CandlesState>>;

#[cfg(test)]
mod tests {
    use super::{Candle, CandlesState, Timestamp};
    use crate::models::Interval;
    use rust_decimal::Decimal;
    use std::str::FromStr;

    fn create_candle(
        open_time: u64,
        open: &str,
        high: &str,
        low: &str,
        close: &str,
        volume: &str,
    ) -> Candle {
        Candle {
            open_time: Timestamp::from_milliseconds(open_time),
            open: Decimal::from_str(open).unwrap(),
            high: Decimal::from_str(high).unwrap(),
            low: Decimal::from_str(low).unwrap(),
            close: Decimal::from_str(close).unwrap(),
            volume: Decimal::from_str(volume).unwrap(),
            taker_buy_volume: Decimal::from_str(volume).unwrap() / Decimal::from(4),
        }
    }

    #[test]
    fn test_candles_buffer_push_and_to_vec() {
        let mut buffer = CandlesState::new(3, Interval::M1);

        let candle1 = create_candle(1, "100.0", "110.0", "90.0", "105.0", "1000.0");
        let candle2 = create_candle(2, "105.0", "115.0", "95.0", "110.0", "1500.0");
        let candle3 = create_candle(3, "110.0", "120.0", "100.0", "115.0", "2000.0");
        let candle4 = create_candle(4, "115.0", "125.0", "105.0", "120.0", "2500.0");
        let candle5 = create_candle(4, "116.0", "125.0", "105.0", "120.0", "2500.0");

        buffer.push(candle1);
        buffer.push(candle2);
        buffer.push(candle3);

        let vec = buffer.to_vec();
        assert_eq!(vec.len(), 3);
        assert_eq!(vec[0].open_time, candle1.open_time);
        assert_eq!(vec[1].open_time, candle2.open_time);
        assert_eq!(vec[2].open_time, candle3.open_time);

        buffer.push(candle4);
        let vec = buffer.to_vec();
        assert_eq!(vec.len(), 3);
        assert_eq!(vec[0].open_time, candle2.open_time);
        assert_eq!(vec[1].open_time, candle3.open_time);
        assert_eq!(vec[2].open_time, candle4.open_time);
        assert_eq!(vec[2].open, candle4.open);

        // test update existing
        buffer.push(candle5);
        let vec = buffer.to_vec();
        assert_eq!(vec.len(), 3);
        assert_eq!(vec[1].open_time, candle3.open_time);
        assert_eq!(vec[2].open_time, candle5.open_time);
        assert_eq!(vec[2].open, candle5.open);

        let last_candle = buffer.last().unwrap();
        assert_eq!(last_candle.open_time, candle5.open_time);
    }

    #[test]
    fn test_to_candle() {
        let mut buffer = CandlesState::new(5, Interval::M1);

        let candle1 = create_candle(0, "100.0", "110.0", "90.0", "105.0", "1000.0");
        let candle2 = create_candle(60_000, "105.0", "115.0", "95.0", "110.0", "1500.0");
        let candle3 = create_candle(120_000, "110.0", "120.0", "100.0", "115.0", "2000.0");

        buffer.push(candle1);
        buffer.push(candle2);
        buffer.push(candle3);

        let aggregated_candle = buffer.to_candle(&Interval::M5).unwrap();
        assert_eq!(aggregated_candle.open_time, Timestamp::from_milliseconds(0));
        assert_eq!(aggregated_candle.open, Decimal::from_str("100.0").unwrap());
        assert_eq!(aggregated_candle.high, Decimal::from_str("120.0").unwrap());
        assert_eq!(aggregated_candle.low, Decimal::from_str("90.0").unwrap());
        assert_eq!(aggregated_candle.close, Decimal::from_str("115.0").unwrap());
        assert_eq!(
            aggregated_candle.volume,
            Decimal::from_str("4500.0").unwrap()
        );
        assert_eq!(aggregated_candle.taker_buy_volume, Decimal::from(1125));
        assert_eq!(aggregated_candle.taker_imbalance(), Decimal::from(-2250));
    }

    fn candle_at(seconds: u64) -> Candle {
        Candle {
            open_time: Timestamp::from_seconds(seconds),
            open: Decimal::from(1),
            high: Decimal::from(1),
            low: Decimal::from(1),
            close: Decimal::from(1),
            volume: Decimal::from(1),
            taker_buy_volume: Decimal::from(1),
        }
    }

    #[test]
    fn replace_history_ignores_stale_interval() {
        let mut buffer = CandlesState::new(10, Interval::M5);
        buffer.push(candle_at(300));
        assert!(!buffer.replace_history(Interval::M1, vec![candle_at(0), candle_at(60)]));
        assert_eq!(buffer.to_vec().len(), 1);
        assert_eq!(buffer.interval, Interval::M5);
    }

    #[test]
    fn replace_history_keeps_newer_live_candle() {
        let mut buffer = CandlesState::new(10, Interval::M1);
        buffer.push(candle_at(300));
        assert!(buffer.replace_history(Interval::M1, vec![candle_at(180), candle_at(240)]));
        let v = buffer.to_vec();
        assert_eq!(v.len(), 3);
        assert_eq!(v.last().unwrap().open_time, Timestamp::from_seconds(300));
    }

    #[test]
    fn replace_history_preserves_online() {
        let mut buffer = CandlesState::new(10, Interval::M1);
        buffer.online = true;
        assert!(buffer.replace_history(Interval::M1, vec![candle_at(60)]));
        assert!(buffer.online);
    }
}
