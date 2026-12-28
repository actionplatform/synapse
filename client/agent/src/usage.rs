use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use synapse_protocol::{Rejected, Usage, IDLE_USAGE_SECS, USAGE_SECS};
#[cfg(not(unix))]
use sysinfo::Disks;
use sysinfo::System;

use crate::Agent;

const UNSUPPORTED_PAUSE: Duration = Duration::from_secs(60);
/// A phone reports less often, to save its battery.
const PAUSE: Duration = Duration::from_secs(if cfg!(target_os = "android") { IDLE_USAGE_SECS } else { USAGE_SECS });
/// How soon a node tells about its machine after it joins. The processor needs a moment to be measured.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const IDLE_PAUSE: Duration = Duration::from_secs(IDLE_USAGE_SECS);
/// The change of the processor, in points, that an idle node reports at once.
const CPU_STEP: f32 = 20.0;
/// The part of the memory or of the disk whose change an idle node reports at once.
const SIZE_STEP: u64 = 20;

fn megabytes(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

/// The processors of the machine, whatever part of them the system gives to this program now.
#[cfg(unix)]
fn installed_cores() -> usize {
    usize::try_from(unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) }).unwrap_or_default()
}

#[cfg(not(unix))]
fn installed_cores() -> usize {
    0
}

/// The processors that tasks can use. Android gives an app fewer of them while it is in the background, and more again
/// when it runs work, so all of them count there.
pub(crate) fn cores() -> usize {
    let allowed = thread::available_parallelism().map_or(1, |cores| cores.get());

    if cfg!(target_os = "android") {
        return allowed.max(installed_cores());
    }

    allowed
}

/// Free and total bytes of the file system that holds `path`. The system is asked about the folder itself, because the
/// list of mounts an Android app can read leaves out the one with its files.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub(crate) fn disk(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut found = std::mem::MaybeUninit::<libc::statvfs>::uninit();

    if unsafe { libc::statvfs(path.as_ptr(), found.as_mut_ptr()) } != 0 {
        return None;
    }

    let found = unsafe { found.assume_init() };
    let bytes = |blocks: u64| blocks.saturating_mul(found.f_frsize as u64);

    Some((bytes(found.f_bavail as u64), bytes(found.f_blocks as u64)))
}

/// Free and total bytes of the disk that holds `path`.
#[cfg(not(unix))]
pub(crate) fn disk(path: &Path) -> Option<(u64, u64)> {
    Disks::new_with_refreshed_list()
        .iter()
        .filter(|disk| path.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| (disk.available_space(), disk.total_space()))
}

/// Whether the system shows its processor time to the agent. Android hides it from apps.
fn shows_cpu() -> bool {
    !cfg!(target_os = "android") || std::fs::read_to_string("/proc/stat").is_ok_and(|stat| stat.starts_with("cpu "))
}

struct Sampler {
    system: System,
    slots: usize,
    shows_cpu: bool,
}

impl Sampler {
    fn new(slots: usize) -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();

        Self {
            system,
            slots,
            shows_cpu: shows_cpu(),
        }
    }

    fn sample(&mut self, work_dir: &Path, on_battery: Option<bool>) -> Usage {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();

        let disk = disk(work_dir);

        Usage {
            cpu_percent: self.shows_cpu.then(|| self.system.global_cpu_usage()),
            memory_used_mb: megabytes(self.system.used_memory()),
            memory_total_mb: megabytes(self.system.total_memory()),
            disk_free_mb: disk.map(|(free, _)| megabytes(free)),
            disk_total_mb: disk.map(|(_, total)| megabytes(total)),
            slots: self.slots,
            on_battery,
        }
    }
}

fn moved(before: u64, now: u64, total: u64) -> bool {
    before.abs_diff(now) > total / SIZE_STEP
}

/// Whether the machine changed enough to tell the server before the next report is due.
fn differs(before: &Usage, now: &Usage) -> bool {
    let cpu = before.cpu_percent.zip(now.cpu_percent).is_some_and(|(before, now)| (before - now).abs() >= CPU_STEP);
    let disk = (before.disk_free_mb.unwrap_or_default(), now.disk_free_mb.unwrap_or_default());

    cpu || before.on_battery != now.on_battery
        || moved(before.memory_used_mb, now.memory_used_mb, now.memory_total_mb)
        || moved(disk.0, disk.1, now.disk_total_mb.unwrap_or_default())
}

impl Agent {
    pub(crate) fn report_usage(self: &Arc<Self>, slots: usize) {
        let mut sampler = Sampler::new(slots);
        let mut pause = FIRST_PAUSE;
        let mut last: Option<(Instant, Usage)> = None;

        while !self.control.signal.stopped() {
            thread::sleep(std::mem::replace(&mut pause, PAUSE));

            if cfg!(target_os = "android") && self.control.signal.paused() {
                continue;
            }

            let usage = sampler.sample(&self.work_dir, self.control.on_battery());
            let idle = self.control.status().running == 0;

            if idle && last.as_ref().is_some_and(|(at, before)| at.elapsed() < IDLE_PAUSE && !differs(before, &usage)) {
                continue;
            }

            let reported = Instant::now();

            let unsupported = match self.server.http().report_usage(&self.agent_id(), &usage) {
                Ok(answer) => {
                    self.control.set_limits(answer.limits);

                    if let Some(order) = answer.install {
                        self.take_order(order);
                    }

                    last = Some((reported, usage));

                    false
                }
                Err(error) => {
                    self.control.heed(&error);
                    last = None;

                    error.downcast_ref::<Rejected>().is_some_and(|rejected| matches!(rejected.status.as_u16(), 403 | 405))
                }
            };

            if unsupported {
                pause = UNSUPPORTED_PAUSE;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_stays_within_the_machine() {
        let mut sampler = Sampler::new(3);

        thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);

        let usage = sampler.sample(&std::env::temp_dir(), Some(true));

        assert!((0.0..=100.0).contains(&usage.cpu_percent.unwrap()));
        assert!(usage.memory_total_mb > 0);
        assert!(usage.memory_used_mb <= usage.memory_total_mb);
        assert!(usage.disk_free_mb <= usage.disk_total_mb);
        assert!(usage.disk_total_mb.is_some_and(|total| total > 0));
        assert_eq!(usage.slots, 3);
        assert_eq!(usage.on_battery, Some(true));
    }

    #[cfg(unix)]
    #[test]
    fn the_machine_has_at_least_the_processors_that_tasks_can_use() {
        assert!(installed_cores() >= cores());
    }

    #[test]
    fn an_idle_node_reports_only_what_changed() {
        let before = Usage {
            cpu_percent: Some(5.0),
            memory_used_mb: 1000,
            memory_total_mb: 8000,
            disk_free_mb: Some(50_000),
            disk_total_mb: Some(100_000),
            slots: 4,
            on_battery: Some(false),
        };
        let with = |change: fn(&mut Usage)| {
            let mut now = before.clone();
            change(&mut now);

            differs(&before, &now)
        };

        assert!(!with(|_| {}));
        assert!(!with(|now| now.cpu_percent = Some(15.0)));
        assert!(!with(|now| now.memory_used_mb = 1300));
        assert!(with(|now| now.cpu_percent = Some(60.0)));
        assert!(with(|now| now.memory_used_mb = 2000));
        assert!(with(|now| now.disk_free_mb = Some(40_000)));
        assert!(with(|now| now.on_battery = Some(true)));
    }
}
