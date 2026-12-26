use std::sync::{Arc, Mutex, MutexGuard};

use synapse_runtime::Signal;

#[derive(Clone, Default)]
pub struct Status {
    pub joined: bool,
    pub running: usize,
    pub completed: u64,
    pub failed: u64,
    pub message: String,
}

/// Lets another thread pause, stop and watch an agent.
#[derive(Default)]
pub struct Control {
    pub(crate) signal: Arc<Signal>,
    status: Mutex<Status>,
}

impl Control {
    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// While paused, the agent takes no task. A running one waits, and is given up after a minute.
    pub fn set_paused(&self, paused: bool) {
        self.signal.set_paused(paused);
    }

    pub fn stop(&self) {
        self.signal.stop();
    }

    pub fn status(&self) -> Status {
        self.lock().clone()
    }

    pub(crate) fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.lock());
    }

    pub fn fail(&self, message: String) {
        eprintln!("{message}");
        self.update(|status| status.message = message);
    }
}
