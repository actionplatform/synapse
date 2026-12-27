use std::path::Path;
use std::thread;
use std::time::Duration;

use synapse_protocol::{Rejected, Usage, USAGE_SECS};
use sysinfo::{Disks, System};

use crate::{battery, Agent};

const UNSUPPORTED_PAUSE: Duration = Duration::from_secs(60);

fn megabytes(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

/// Free and total bytes of the disk that holds `path`.
fn disk(disks: &Disks, path: &Path) -> Option<(u64, u64)> {
    disks
        .iter()
        .filter(|disk| path.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| (disk.available_space(), disk.total_space()))
}

struct Sampler {
    system: System,
    disks: Disks,
    slots: usize,
}

impl Sampler {
    fn new(slots: usize) -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();

        Self {
            system,
            disks: Disks::new_with_refreshed_list(),
            slots,
        }
    }

    fn sample(&mut self, work_dir: &Path) -> Usage {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.disks.refresh(true);

        let disk = disk(&self.disks, work_dir);

        Usage {
            cpu_percent: self.system.global_cpu_usage(),
            memory_used_mb: megabytes(self.system.used_memory()),
            memory_total_mb: megabytes(self.system.total_memory()),
            disk_free_mb: disk.map(|(free, _)| megabytes(free)),
            disk_total_mb: disk.map(|(_, total)| megabytes(total)),
            slots: self.slots,
            on_battery: battery::on_battery(),
        }
    }
}

impl Agent {
    pub(crate) fn report_usage(&self, slots: usize) {
        if cfg!(target_os = "android") {
            return;
        }

        let mut sampler = Sampler::new(slots);
        let mut pause = Duration::from_secs(USAGE_SECS);

        while !self.control.signal.stopped() {
            thread::sleep(pause);

            let usage = sampler.sample(&self.work_dir);
            let sent = self.client.report_usage(&self.agent_id(), &usage);

            let unsupported = sent.is_err_and(|error| {
                error
                    .downcast_ref::<Rejected>()
                    .is_some_and(|rejected| matches!(rejected.status.as_u16(), 403 | 405))
            });

            pause = if unsupported {
                UNSUPPORTED_PAUSE
            } else {
                Duration::from_secs(USAGE_SECS)
            };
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

        let usage = sampler.sample(&std::env::temp_dir());

        assert!((0.0..=100.0).contains(&usage.cpu_percent));
        assert!(usage.memory_total_mb > 0);
        assert!(usage.memory_used_mb <= usage.memory_total_mb);
        assert!(usage.disk_free_mb <= usage.disk_total_mb);
        assert_eq!(usage.slots, 3);
    }
}
