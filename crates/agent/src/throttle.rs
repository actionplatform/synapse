use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::shell::hide;

const RETRY: Duration = Duration::from_secs(2);
const PERIOD_MICROS: u64 = 100_000;

/// The part of each period that a container may use, in microseconds, or no limit.
pub fn quota(pace: Option<u64>) -> String {
    pace.map_or("-1".into(), |millis| (millis * PERIOD_MICROS / 1000).to_string())
}

pub fn period() -> String {
    PERIOD_MICROS.to_string()
}

/// Keeps a running container within the pace of its task.
pub struct Container<'a> {
    name: &'a str,
    pace: Option<u64>,
    tried: Instant,
}

impl<'a> Container<'a> {
    pub fn new(name: &'a str, pace: Option<u64>) -> Self {
        Self {
            name,
            pace,
            tried: Instant::now(),
        }
    }

    pub fn keep(&mut self, pace: Option<u64>) {
        if pace == self.pace || self.tried.elapsed() < RETRY {
            return;
        }

        let mut update = Command::new("docker");
        hide(&mut update);

        let updated = update
            .args(["update", "--cpu-period", &period(), "--cpu-quota", &quota(pace), self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());

        self.tried = Instant::now();

        if updated {
            self.pace = pace;
        }
    }
}

#[cfg(unix)]
pub use unix::Throttle;

#[cfg(unix)]
mod unix {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

    use super::*;

    const LOOK: Duration = Duration::from_millis(200);

    /// Keeps the process group of a command within its pace. The group stops while it is ahead and then goes on, because
    /// these systems give a user without privileges no limit for a group.
    pub struct Throttle {
        group: i32,
        system: System,
        used: HashMap<Pid, u64>,
        since: Option<Instant>,
        ahead: f64,
        stopped: bool,
    }

    impl Throttle {
        pub fn new(child: &Child) -> Self {
            Self {
                group: child.id() as i32,
                system: System::new(),
                used: HashMap::new(),
                since: None,
                ahead: 0.0,
                stopped: false,
            }
        }

        fn signal(&mut self, stop: bool) {
            if self.stopped == stop {
                return;
            }

            let signal = if stop { libc::SIGSTOP } else { libc::SIGCONT };

            unsafe { libc::kill(-self.group, signal) };

            self.stopped = stop;
        }

        /// Milliseconds of processor time the group used since the last call.
        fn worked(&mut self) -> u64 {
            let kind = ProcessRefreshKind::nothing().with_cpu();

            self.system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);

            let used: HashMap<Pid, u64> = self
                .system
                .processes()
                .iter()
                .filter(|(pid, _)| unsafe { libc::getpgid(pid.as_u32() as i32) } == self.group)
                .map(|(pid, process)| (*pid, process.accumulated_cpu_time()))
                .collect();

            let worked = used.iter().map(|(pid, used)| used.saturating_sub(self.used.get(pid).copied().unwrap_or(0))).sum();

            self.used = used;

            worked
        }

        pub fn keep(&mut self, _child: &Child, pace: Option<u64>) {
            let Some(pace) = pace else {
                self.signal(false);
                self.since = None;

                return;
            };

            let Some(since) = self.since else {
                self.worked();
                self.since = Some(Instant::now());
                self.ahead = 0.0;

                return;
            };

            let elapsed = since.elapsed();

            if elapsed < LOOK && !self.stopped {
                return;
            }

            let worked = if self.stopped { 0 } else { self.worked() };
            let allowed = elapsed.as_secs_f64() * pace as f64;

            self.since = Some(Instant::now());
            self.ahead = (self.ahead + worked as f64 - allowed).max(0.0);
            self.signal(self.ahead > 0.0);
        }
    }

    impl Drop for Throttle {
        fn drop(&mut self) {
            self.signal(false);
        }
    }
}
