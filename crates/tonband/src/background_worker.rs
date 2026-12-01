//! Generic background worker thread for async tasks (analysis, rendering).
//!
//! Both [`BackgroundAnalyzer`](crate::background_analyzer::BackgroundAnalyzer) and
//! [`BackgroundRenderer`](crate::background_renderer::BackgroundRenderer) follow
//! the same pattern: a bounded channel feeds requests to a long-lived thread
//! that wraps each handler invocation in [`std::panic::catch_unwind`].

use crossbeam_channel::{Sender, bounded};

/// Default bounded-channel capacity shared by all background workers.
pub const DEFAULT_WORKER_CHANNEL_CAPACITY: usize = 16;

/// A generic background worker thread wrapper that handles request queuing,
/// panic handling, and thread lifecycle.
#[derive(Debug)]
pub struct BackgroundWorker<T: Send + 'static> {
    sender: Sender<T>,
}

impl<T: Send + 'static> BackgroundWorker<T> {
    /// Attempts to spawn a `BackgroundWorker` thread with the given name and capacity.
    ///
    /// # Errors
    ///
    /// Returns the OS [`std::io::Error`] if spawning the worker thread fails.
    pub fn try_new<F>(name: &'static str, capacity: usize, worker_fn: F) -> std::io::Result<Self>
    where
        F: Fn(T) + Send + Sync + 'static,
    {
        let (sender, receiver) = bounded::<T>(capacity);
        let worker_fn = std::sync::Arc::new(worker_fn);

        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                crate::logging::info!("{name} thread started.");
                while let Ok(request) = receiver.recv() {
                    let fn_clone = worker_fn.clone();
                    let result =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                            fn_clone(request);
                        }));
                    if let Err(panic_info) = result {
                        crate::logging::error!("{name} panicked: {panic_info:?}");
                    }
                }
                crate::logging::info!("{name} thread stopping.");
            })?;

        Ok(Self { sender })
    }

    /// Creates a new `BackgroundWorker` with a thread name, channel capacity,
    /// and worker function.
    ///
    /// If OS thread creation fails, logs the error and returns a disconnected
    /// worker handle whose [`Self::send`] calls return `Err(SendError)`.
    #[must_use]
    pub fn new<F>(name: &'static str, capacity: usize, worker_fn: F) -> Self
    where
        F: Fn(T) + Send + Sync + 'static,
    {
        match Self::try_new(name, capacity, worker_fn) {
            Ok(worker) => worker,
            Err(err) => {
                crate::logging::error!("Failed to spawn {name} background worker thread: {err}");
                let (sender, _dropped_receiver) = bounded::<T>(capacity);
                Self { sender }
            }
        }
    }

    /// Sends a request to the background worker.
    ///
    /// # Errors
    ///
    /// Returns a [`crossbeam_channel::SendError`] if the worker thread has
    /// stopped and the receiving channel is disconnected.
    pub fn send(&self, request: T) -> Result<(), crossbeam_channel::SendError<T>> {
        self.sender.send(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_worker_processes_requests() {
        let (reply_tx, reply_rx) = crossbeam_channel::bounded(4);

        let worker = BackgroundWorker::try_new("test", 4, move |val: i32| {
            reply_tx.send(val * 2).expect("reply send failed");
        })
        .expect("worker thread spawns");

        worker.send(21).expect("send failed");
        let result = reply_rx.recv_timeout(std::time::Duration::from_secs(2));
        assert_eq!(result.unwrap(), 42);
    }

    #[test]
    fn test_worker_survives_panic() {
        let (reply_tx, reply_rx) = crossbeam_channel::bounded(4);
        let worker = BackgroundWorker::new("panic-test", 4, move |val: i32| {
            assert!(val != 0, "intentional test panic");
            reply_tx.send(val).expect("reply send failed");
        });

        // This should panic but not kill the thread
        worker.send(0).expect("send failed");

        // Next request should still work
        worker.send(7).expect("send failed");
        let result = reply_rx.recv_timeout(std::time::Duration::from_secs(2));
        assert_eq!(result.unwrap(), 7);
    }
}
