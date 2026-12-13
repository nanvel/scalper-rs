use crate::models::{Log, LogLevel};
use std::future::Future;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;
use tokio::runtime;
use tokio::sync::oneshot;
use tokio::time::sleep;

/// Runs an exchange's stream futures on a background thread until `stop()`.
#[derive(Default)]
pub struct StreamRunner {
    stop_tx: Option<oneshot::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl StreamRunner {
    /// Spawns a thread with its own tokio runtime that drives `streams`
    /// until it completes or `stop()` is called.
    pub fn start<F>(&mut self, logs_sender: Sender<Log>, streams: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let handle = thread::spawn(move || {
            let rt = runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .expect("Failed to build tokio runtime for streams");

            rt.block_on(async move {
                tokio::select! {
                    _ = streams => {}

                    _ = shutdown_rx => {
                        logs_sender.send(
                            Log::new(
                                LogLevel::Info,
                                "Shutting down market stream listener".to_string(),
                                None,
                            )).ok();
                    }
                }

                sleep(Duration::from_millis(10)).await;
            });
        });

        self.stop_tx = Some(shutdown_tx);
        self.handle = Some(handle);
    }

    /// Signals the streams to stop and waits for the thread to exit. Safe to call twice.
    pub fn stop(&mut self) {
        if let Some(stop_tx) = self.stop_tx.take() {
            let _ = stop_tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn stop_cancels_streams_and_logs() {
        let (logs_tx, logs_rx) = mpsc::channel();
        let mut runner = StreamRunner::default();
        runner.start(logs_tx, std::future::pending());
        runner.stop();
        let log = logs_rx.try_recv().unwrap();
        assert_eq!(log.message, "Shutting down market stream listener");
        runner.stop();
    }

    #[test]
    fn stop_without_start_is_noop() {
        StreamRunner::default().stop();
    }
}
