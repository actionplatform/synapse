use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::Result;

use synapse_protocol::Rejected;

const STEP: Duration = Duration::from_millis(250);

/// The lease is gone: the server gave the task to another node, or restarted and no longer knows this one.
fn ended(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|rejected| matches!(rejected.status.as_u16(), 403 | 404 | 409))
}

/// Keeps the lease of a task until it is dropped.
pub struct Heartbeat {
    stop: Arc<AtomicBool>,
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
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();

        let thread = thread::spawn(move || {
            let mut waited = Duration::ZERO;

            while !stopped.load(Ordering::Relaxed) {
                thread::sleep(STEP);
                waited += STEP;

                if waited < interval {
                    continue;
                }

                waited = Duration::ZERO;

                if let Err(error) = beat() {
                    eprintln!("task {task_id}: heartbeat failed: {error:#}");
                    lost.fetch_or(ended(&error), Ordering::Relaxed);
                }
            }
        });

        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);

        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use anyhow::bail;

    use super::*;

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
