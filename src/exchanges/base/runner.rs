use crate::models::{Log, LogLevel};
use std::future::Future;
use std::sync::mpsc::Sender;
use std::time::Duration;
use tokio::runtime::{self, Handle, Runtime};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::sleep;

/// Owns an exchange's tokio runtime: runs its stream futures until `stop()`,
/// and lends a `Handle` to its clients for their blocking (`*_sync`) calls.
/// Dropping it shuts the runtime down.
pub struct StreamRunner {
    runtime: Runtime,
    stop_tx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl StreamRunner {
    pub fn new() -> Self {
        Self {
            runtime: runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("Failed to build exchange tokio runtime"),
            stop_tx: None,
            task: None,
        }
    }

    /// Handle to the runtime, for clients to `block_on` from non-runtime threads.
    pub fn handle(&self) -> Handle {
        self.runtime.handle().clone()
    }

    /// Drives `streams` on the runtime until it completes or `stop()` is called.
    pub fn start<F>(&mut self, logs_sender: Sender<Log>, streams: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let task = self.runtime.spawn(async move {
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

        self.stop_tx = Some(shutdown_tx);
        self.task = Some(task);
    }

    /// Signals the streams to stop and waits for them to finish. Safe to call twice.
    /// Must be called from outside the runtime (like the UI thread).
    pub fn stop(&mut self) {
        if let Some(stop_tx) = self.stop_tx.take() {
            let _ = stop_tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = self.runtime.block_on(task);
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
        let mut runner = StreamRunner::new();
        runner.start(logs_tx, std::future::pending());
        runner.stop();
        let log = logs_rx.try_recv().unwrap();
        assert_eq!(log.message, "Shutting down market stream listener");
        runner.stop();
    }

    #[test]
    fn stop_without_start_is_noop() {
        StreamRunner::new().stop();
    }

    #[test]
    fn handle_blocks_on_from_other_threads_while_streams_run() {
        let (logs_tx, _logs_rx) = mpsc::channel();
        let mut runner = StreamRunner::new();
        runner.start(logs_tx, std::future::pending());
        let handle = runner.handle();
        let got = std::thread::spawn(move || {
            handle.block_on(async {
                sleep(Duration::from_millis(1)).await;
                42
            })
        })
        .join()
        .unwrap();
        assert_eq!(got, 42);
        runner.stop();
    }

    #[test]
    fn drop_without_stop_cancels_streams() {
        let (logs_tx, _logs_rx) = mpsc::channel();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let mut runner = StreamRunner::new();
        runner.start(logs_tx, async move {
            std::future::pending::<()>().await;
            drop(done_tx);
        });
        drop(runner);
        // The streams future was dropped, so its sender is gone.
        assert!(done_rx.blocking_recv().is_err());
    }
}
