use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use synapse_protocol::{replaced, revoked, NodeLimits};
use synapse_runtime::Signal;

use crate::battery;

const STEP: Duration = Duration::from_millis(20);
const MIN_PACE: u64 = 10;
const LEAVE_LIMIT: Duration = Duration::from_secs(3);
pub(crate) const REVOKED: &str = "this machine was revoked: it joins again only as a new node, with a new key";
const REPLACED: &str = "another agent of this device joined the cluster, so this one stopped";

#[derive(Clone, Default)]
pub struct Status {
    pub joined: bool,
    /// The cluster shut this node out. Only a new key joins again.
    pub revoked: bool,
    /// Another agent of the same device took the place of this one.
    pub replaced: bool,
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
    present: AtomicBool,
    no_install: AtomicBool,
    device: Mutex<Option<String>>,
    shell: Mutex<Vec<String>>,
    battery: Mutex<Option<bool>>,
    limits: Mutex<NodeLimits>,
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

    /// Names the device, which the agent cannot do on every system. The server sees only a hash. Call it before the
    /// agent runs.
    pub fn set_device(&self, machine: String) {
        *self.device.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(machine);
    }

    pub(crate) fn device(&self) -> Option<String> {
        self.device.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Gives a program and its first arguments that take the place of `sh`, on a system whose own is of no use to the
    /// tasks, such as Android. `-c` and the command follow them. Call it before the agent runs.
    pub fn set_shell(&self, command: Vec<String>) {
        *self.shell.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = command;
    }

    pub(crate) fn shell(&self) -> Vec<String> {
        self.shell.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Tells whether the machine runs on its battery, on a system that hides it from the agent, such as Android. The
    /// next report to the server carries it.
    pub fn set_on_battery(&self, on_battery: bool) {
        *self.battery.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(on_battery);
    }

    /// Lets the owner of the cluster install tools on this machine, or not. It is allowed until the machine says no.
    pub fn set_remote_install(&self, allowed: bool) {
        self.no_install.store(!allowed, Ordering::SeqCst);
    }

    pub fn remote_install(&self) -> bool {
        !self.no_install.load(Ordering::SeqCst)
    }

    pub(crate) fn on_battery(&self) -> Option<bool> {
        let told = *self.battery.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        told.or_else(battery::on_battery)
    }

    pub(crate) fn set_present(&self, present: bool) {
        self.present.store(present, Ordering::SeqCst);
    }

    /// Stops and waits, for no longer than `limit`, until no command is running. Answers whether all of them ended.
    /// Then gives the agent a moment to leave the cluster.
    pub fn stop_commands(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;

        self.stop();

        while self.commands.load(Ordering::SeqCst) > 0 {
            if Instant::now() >= deadline {
                return false;
            }

            thread::sleep(STEP);
        }

        let deadline = deadline.min(Instant::now() + LEAVE_LIMIT);

        while self.present.load(Ordering::SeqCst) && Instant::now() < deadline {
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
        self.share();
    }

    /// Takes the limits the server keeps for this node. They apply to the running tasks too.
    pub(crate) fn set_limits(&self, limits: NodeLimits) {
        let mut current = self.limits.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        if *current == limits {
            return;
        }

        println!("new limits of this node: {limits:?}");
        *current = limits;
        drop(current);

        self.share();
    }

    /// Splits the processors the node may use evenly between its tasks.
    fn share(&self) {
        let running = self.lock().running.max(1) as u64;
        let limit = self.limits.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).cpu_millis;

        self.signal.set_pace(limit.map(|millis| (millis / running).max(MIN_PACE)));
    }

    /// Keeps the last problem. Nothing replaces the message of a node that was revoked or replaced.
    pub fn fail(&self, message: String) {
        eprintln!("{message}");

        self.update(|status| {
            if !status.revoked && !status.replaced {
                status.message = message;
            }
        });
    }

    /// Stops the agent and its tasks when the server answered that the node was revoked or replaced.
    pub(crate) fn heed(&self, error: &anyhow::Error) -> bool {
        let revoked = revoked(error);

        if !revoked && !replaced(error) {
            return false;
        }

        self.update(|status| {
            status.joined = false;
            status.revoked |= revoked;
            status.replaced |= !revoked;
            status.message = if status.revoked { REVOKED } else { REPLACED }.into();
        });

        self.stop();

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_tasks_share_the_processors() {
        let control = Control::default();
        let limits = NodeLimits {
            cpu_millis: Some(2000),
            ..NodeLimits::default()
        };

        assert_eq!(control.signal.pace(), None);

        control.set_limits(limits);
        assert_eq!(control.signal.pace(), Some(2000));

        control.update(|status| status.running = 4);
        assert_eq!(control.signal.pace(), Some(500));

        control.set_limits(NodeLimits::default());
        assert_eq!(control.signal.pace(), None);
    }
}
