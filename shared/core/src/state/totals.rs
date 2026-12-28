use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// What all the clusters keep together. Only the holder of the store changes it.
#[derive(Default)]
pub(crate) struct Totals {
    bytes: AtomicU64,
    tasks: AtomicUsize,
}

impl Totals {
    pub(crate) fn change(&self, before: (u64, usize), after: (u64, usize)) {
        self.bytes.fetch_add(after.0, Ordering::Relaxed);
        self.bytes.fetch_sub(before.0, Ordering::Relaxed);
        self.tasks.fetch_add(after.1, Ordering::Relaxed);
        self.tasks.fetch_sub(before.1, Ordering::Relaxed);
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub(crate) fn tasks(&self) -> usize {
        self.tasks.load(Ordering::Relaxed)
    }
}
