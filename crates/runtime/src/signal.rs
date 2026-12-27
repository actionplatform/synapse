use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

const MAX_HOLD: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
struct State {
    paused: bool,
    stopped: bool,
}

/// Pauses or stops the tasks that share it, while they run.
#[derive(Debug, Default)]
pub struct Signal {
    state: Mutex<State>,
    changed: Condvar,
}

impl Signal {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn set_paused(&self, paused: bool) {
        self.lock().paused = paused;
        self.changed.notify_all();
    }

    pub fn stop(&self) {
        self.lock().stopped = true;
        self.changed.notify_all();
    }

    pub fn paused(&self) -> bool {
        self.lock().paused
    }

    pub fn stopped(&self) -> bool {
        self.lock().stopped
    }

    /// Waits while paused. Answers whether to go on: a stop or a long pause ends the task.
    pub fn hold(&self) -> bool {
        self.wait(MAX_HOLD)
    }

    pub fn wait(&self, limit: Duration) -> bool {
        let state = self.lock();

        let (state, _) = self
            .changed
            .wait_timeout_while(state, limit, |state| state.paused && !state.stopped)
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        !state.paused && !state.stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn goes_on_after_a_pause_and_ends_after_a_stop() {
        let signal = Arc::new(Signal::default());

        assert!(signal.hold());

        signal.set_paused(true);
        assert!(!signal.wait(Duration::from_millis(10)));

        let waiting = thread::spawn({
            let signal = signal.clone();
            move || signal.hold()
        });

        signal.set_paused(false);
        assert!(waiting.join().unwrap());

        signal.stop();
        assert!(!signal.hold());
    }
}
