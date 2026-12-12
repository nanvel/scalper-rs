use crate::models::{Log, LogLevel};
use std::future::Future;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use tokio::time::sleep;

pub const MIN_BACKOFF: Duration = Duration::from_secs(1);
pub const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// A run that lasted this long counts as healthy, so the next retry starts from `MIN_BACKOFF`.
pub const HEALTHY_AFTER: Duration = Duration::from_secs(60);

pub struct Backoff {
    min: Duration,
    max: Duration,
    current: Duration,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Self {
        Self {
            min,
            max,
            current: min,
        }
    }

    /// Returns the current delay, then doubles it (capped at max).
    pub fn next_delay(&mut self) -> Duration {
        let delay = self.current;
        self.current = (self.current * 2).min(self.max);
        delay
    }

    pub fn reset(&mut self) {
        self.current = self.min;
    }
}

/// Restarts `task` forever with exponential backoff.
/// Logs Warning(name, Some(5)) with the error, or "disconnected" when the task returns Ok.
pub async fn run_forever<F, Fut>(name: &'static str, logs: &Sender<Log>, mut task: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(), Box<dyn std::error::Error>>>,
{
    let mut backoff = Backoff::new(MIN_BACKOFF, MAX_BACKOFF);
    loop {
        let started = Instant::now();
        let message = match task().await {
            Ok(()) => "disconnected".to_string(),
            Err(e) => e.to_string(),
        };
        logs.send(Log::new(
            LogLevel::Warning(name.to_string(), Some(5)),
            message,
            None,
        ))
        .ok();
        if started.elapsed() >= HEALTHY_AFTER {
            backoff.reset();
        }
        sleep(backoff.next_delay()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(v: &[u64]) -> Vec<Duration> {
        v.iter().map(|s| Duration::from_secs(*s)).collect()
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let mut b = Backoff::new(MIN_BACKOFF, MAX_BACKOFF);
        let got: Vec<Duration> = (0..7).map(|_| b.next_delay()).collect();
        assert_eq!(got, secs(&[1, 2, 4, 8, 16, 30, 30]));
    }

    #[test]
    fn backoff_reset_starts_over() {
        let mut b = Backoff::new(MIN_BACKOFF, MAX_BACKOFF);
        b.next_delay();
        b.next_delay();
        b.reset();
        assert_eq!(b.next_delay(), Duration::from_secs(1));
    }
}
