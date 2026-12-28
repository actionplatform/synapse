use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::shell::hide;

const RETRY: Duration = Duration::from_secs(2);
const PERIOD_MICROS: u64 = 100_000;
/// The variable that tells the processes of one command from all the others.
pub const MARK: &str = "SYNAPSE_COMMAND";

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
    use std::ffi::OsString;
    use std::thread;

    use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

    use super::*;

    const LOOK: Duration = Duration::from_millis(200);
    const KILL_ROUNDS: usize = 20;
    const KILL_PAUSE: Duration = Duration::from_millis(10);

    fn alive(process: &Process) -> bool {
        !matches!(process.status(), ProcessStatus::Zombie | ProcessStatus::Dead)
    }

    /// Keeps the processes of a command within its pace. They stop while they are ahead and then go on, because these
    /// systems give a user without privileges no limit for a group.
    pub struct Throttle {
        group: i32,
        /// Nothing for the client of a container.
        mark: Option<OsString>,
        system: System,
        /// The processes of the command at the last look, with the time they started.
        known: HashMap<Pid, u64>,
        used: HashMap<Pid, u64>,
        since: Option<Instant>,
        ahead: f64,
        stopped: bool,
    }

    impl Throttle {
        pub fn new(child: &Child, mark: Option<&str>) -> Self {
            Self {
                group: child.id() as i32,
                mark: mark.map(|mark| format!("{MARK}={mark}").into()),
                system: System::new(),
                known: HashMap::new(),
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

            self.send(signal);
            self.stopped = stop;
        }

        fn send(&self, signal: i32) {
            unsafe { libc::kill(-self.group, signal) };

            for pid in self.known.keys() {
                unsafe { libc::kill(pid.as_u32() as i32, signal) };
            }
        }

        /// Finds the group of the command, the processes that carry its mark, those known before and all their children.
        fn look(&mut self) {
            let kind = ProcessRefreshKind::nothing().without_tasks().with_cpu().with_environ(UpdateKind::OnlyIfNotSet);

            self.system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);

            let own = |pid: &Pid, process: &Process| {
                let marked = |mark| self.known.get(pid) == Some(&process.start_time()) || process.environ().contains(mark);

                let group = unsafe { libc::getpgid(pid.as_u32() as i32) };

                group == self.group || self.mark.as_ref().is_some_and(marked)
            };
            let running: Vec<(&Pid, &Process)> = self.system.processes().iter().filter(|(_, process)| alive(process)).collect();
            let mut found: HashMap<Pid, u64> = running
                .iter()
                .filter(|(pid, process)| own(pid, process))
                .map(|(pid, process)| (**pid, process.start_time()))
                .collect();

            while self.mark.is_some() {
                let children: Vec<(Pid, u64)> = running
                    .iter()
                    .filter(|(pid, process)| {
                        !found.contains_key(*pid) && process.parent().is_some_and(|parent| found.contains_key(&parent))
                    })
                    .map(|(pid, process)| (**pid, process.start_time()))
                    .collect();

                if children.is_empty() {
                    break;
                }

                found.extend(children);
            }

            self.known = found;
        }

        /// Stops the processes of the command until a look finds no new one.
        fn freeze(&mut self) {
            self.look();
            self.send(libc::SIGSTOP);

            for _ in 0..KILL_ROUNDS {
                let before = self.known.clone();

                self.look();

                if self.known == before {
                    return;
                }

                self.send(libc::SIGSTOP);
            }
        }

        /// Kills the processes of the command, also those that started a group or a session of their own. They stop first:
        /// a shell that still runs goes on to its next command when the one it waits for is killed.
        pub fn kill(&mut self) {
            self.freeze();

            for _ in 0..KILL_ROUNDS {
                self.look();
                self.send(libc::SIGKILL);

                if self.known.is_empty() {
                    return;
                }

                thread::sleep(KILL_PAUSE);
            }
        }

        /// Milliseconds of processor time the command used since the last call.
        fn worked(&mut self) -> u64 {
            self.look();

            let used: HashMap<Pid, u64> = self
                .system
                .processes()
                .iter()
                .filter(|(pid, _)| self.known.contains_key(*pid))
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
