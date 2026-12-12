use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Background tasks (order placement, cancels) that must finish before shutdown.
#[derive(Clone, Default)]
pub struct PendingTasks {
    inner: Arc<(Mutex<usize>, Condvar)>,
}

/// Decrements the counter when dropped, so a panicking task still counts down.
struct Guard(Arc<(Mutex<usize>, Condvar)>);

impl Drop for Guard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        let mut count = lock.lock().unwrap_or_else(|e| e.into_inner());
        *count = count.saturating_sub(1);
        cvar.notify_all();
    }
}

impl PendingTasks {
    pub fn spawn<F: FnOnce() + Send + 'static>(&self, f: F) {
        {
            let mut count = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
            *count += 1;
        }
        let guard = Guard(self.inner.clone());
        thread::spawn(move || {
            let _guard = guard;
            f();
        });
    }

    /// Returns `true` if every task finished before the timeout.
    pub fn wait(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, cvar) = &*self.inner;
        let mut count = lock.lock().unwrap_or_else(|e| e.into_inner());
        while *count > 0 {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            count = cvar
                .wait_timeout(count, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn wait_returns_true_after_tasks_finish() {
        let pending = PendingTasks::default();
        let done = Arc::new(AtomicBool::new(false));
        let done_clone = done.clone();
        pending.spawn(move || {
            thread::sleep(Duration::from_millis(50));
            done_clone.store(true, Ordering::SeqCst);
        });
        assert!(pending.wait(Duration::from_secs(1)));
        assert!(done.load(Ordering::SeqCst));
    }

    #[test]
    fn wait_times_out() {
        let pending = PendingTasks::default();
        pending.spawn(|| thread::sleep(Duration::from_millis(500)));
        assert!(!pending.wait(Duration::from_millis(50)));
    }

    #[test]
    fn panicking_task_still_counts_down() {
        let pending = PendingTasks::default();
        pending.spawn(|| panic!("boom"));
        assert!(pending.wait(Duration::from_secs(1)));
    }
}
