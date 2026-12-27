use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use synapse_protocol::revoked;
use synapse_runtime::Signal;

const STEP: Duration = Duration::from_millis(20);
pub(crate) const REVOKED: &str = "this machine was revoked: it joins again only as a new node, with a new key";

#[derive(Clone, Default)]
pub struct Status {
    pub joined: bool,
    /// The cluster shut this node out. Only a new key joins again.
    pub revoked: bool,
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
    commands: AtomicUsize,
}

/// Counts a command until it and its processes ended.
pub(crate) struct Command<'a>(&'a AtomicUsize);

impl Drop for Command<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Control {
    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// While paused, the agent takes no task. A running module waits and a running command goes on. Both are given up
    /// after a minute.
    pub fn set_paused(&self, paused: bool) {
        self.signal.set_paused(paused);
    }

    pub fn stop(&self) {
        self.signal.stop();
    }

    /// Stops and waits, for no longer than `limit`, until no command is running. Answers whether all of them ended.
    pub fn stop_commands(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;

        self.stop();

        while self.commands.load(Ordering::SeqCst) > 0 {
            if Instant::now() >= deadline {
                return false;
            }

            thread::sleep(STEP);
        }

        true
    }

    pub(crate) fn command(&self) -> Command<'_> {
        self.commands.fetch_add(1, Ordering::SeqCst);

        Command(&self.commands)
    }

    pub fn status(&self) -> Status {
        self.lock().clone()
    }

    pub(crate) fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.lock());
    }

    /// Keeps the last problem. Nothing replaces the message of a revoked node.
    pub fn fail(&self, message: String) {
        eprintln!("{message}");

        self.update(|status| {
            if !status.revoked {
                status.message = message;
            }
        });
    }

    /// Stops the agent and its tasks when the server answered that the node was revoked.
    pub(crate) fn heed(&self, error: &anyhow::Error) -> bool {
        if !revoked(error) {
            return false;
        }

        self.update(|status| {
            status.joined = false;
            status.revoked = true;
            status.message = REVOKED.into();
        });

        self.stop();

        true
    }
}
