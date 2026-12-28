use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::Result;

use synapse_protocol::Rejected;

/// The lease is gone: the server gave the task to another node, or restarted and no longer knows this one.
fn ended(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|rejected| matches!(rejected.status.as_u16(), 403 | 404 | 409))
}

/// Keeps the lease of a task until it is dropped.
pub struct Heartbeat {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Heartbeat {
    /// Calls `beat` every `interval`, and sets `lost` when the server took the task back.
    pub fn start(
        task_id: u64,
        interval: Duration,
        lost: Arc<AtomicBool>,
        beat: impl Fn() -> Result<()> + Send + 'static,
    ) -> Self {
        let (stop, stopped) = mpsc::channel();

        let thread = thread::spawn(move || {
            while stopped.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
                if let Err(error) = beat() {
                    tracing::warn!("task {task_id}: heartbeat failed: {error:#}");
                    lost.fetch_or(ended(&error), Ordering::Relaxed);
                }
            }
        });

        Self {
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for Heartbeat {
    fn drop(&mut self) {
        drop(self.stop.take());

        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    use anyhow::bail;

    use super::*;

    const STEP: Duration = Duration::from_millis(100);

    #[test]
    fn dropping_does_not_wait_for_the_next_beat() {
        let beat = Heartbeat::start(1, Duration::from_secs(60), Arc::default(), || Ok(()));
        let started = Instant::now();

        drop(beat);

        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn an_early_return_ends_the_heartbeat() {
        let beats = Arc::new(AtomicUsize::new(0));
        let counted = beats.clone();

        let fail = || -> Result<()> {
            let _beat = Heartbeat::start(1, STEP, Arc::default(), move || {
                counted.fetch_add(1, Ordering::Relaxed);

                Ok(())
            });

            thread::sleep(STEP * 3);

            bail!("no work directory")
        };

        assert!(fail().is_err());

        let sent = beats.load(Ordering::Relaxed);

        thread::sleep(STEP * 3);

        assert!(sent > 0);
        assert_eq!(beats.load(Ordering::Relaxed), sent);
        assert_eq!(Arc::strong_count(&beats), 1);
    }
}
