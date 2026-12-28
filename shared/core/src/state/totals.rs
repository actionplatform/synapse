use std::ops::Add;
use std::sync::atomic::{AtomicU64, Ordering};

/// What a cluster takes from the limits of the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Amount {
    pub bytes: u64,
    pub tasks: u64,
    pub nodes: u64,
}

impl Add for Amount {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_add(other.bytes),
            tasks: self.tasks + other.tasks,
            nodes: self.nodes + other.nodes,
        }
    }
}

/// What all the clusters of a server take together. The holders of different clusters change it at the same time.
#[derive(Default)]
pub(crate) struct Totals {
    bytes: AtomicU64,
    tasks: AtomicU64,
    nodes: AtomicU64,
}

fn shift(total: &AtomicU64, before: u64, after: u64) {
    if after >= before {
        total.fetch_add(after - before, Ordering::Relaxed);
    } else {
        total.fetch_sub(before - after, Ordering::Relaxed);
    }
}

fn take(total: &AtomicU64, extra: u64, most: u64) -> bool {
    let fits = |held: u64| held.checked_add(extra).filter(|held| *held <= most);

    total.fetch_update(Ordering::Relaxed, Ordering::Relaxed, fits).is_ok()
}

impl Totals {
    pub(crate) fn change(&self, before: Amount, after: Amount) {
        shift(&self.bytes, before.bytes, after.bytes);
        shift(&self.tasks, before.tasks, after.tasks);
        shift(&self.nodes, before.nodes, after.nodes);
    }

    /// Counts more bytes, unless the total would pass `most`.
    pub(crate) fn take_bytes(&self, extra: u64, most: u64) -> bool {
        take(&self.bytes, extra, most)
    }

    pub(crate) fn take_tasks(&self, extra: usize, most: usize) -> bool {
        take(&self.tasks, extra as u64, most as u64)
    }

    pub(crate) fn take_node(&self, most: usize) -> bool {
        take(&self.nodes, 1, most as u64)
    }

    #[cfg(test)]
    pub(crate) fn now(&self) -> Amount {
        Amount {
            bytes: self.bytes.load(Ordering::Relaxed),
            tasks: self.tasks.load(Ordering::Relaxed),
            nodes: self.nodes.load(Ordering::Relaxed),
        }
    }
}
