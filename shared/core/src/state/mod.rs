mod cluster;
mod kept;
mod release;
mod repair;
mod request;
mod restore;
#[cfg(test)]
mod tests;
mod totals;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::StatusCode;

use crate::journal::Journal;
use crate::limits::{Denied, Limits};
use totals::Totals;

pub use cluster::Cluster;
pub use kept::{Kept, Weighed};
pub use restore::SavedTask;

pub(crate) use request::{key, same, sent};

/// What each thing the server keeps costs besides its own bytes.
pub(crate) const ITEM_BYTES: u64 = 1024;
pub(crate) const KEEP_FINISHED: Duration = Duration::from_secs(600);

pub(crate) fn idle(since: SystemTime) -> Duration {
    since.elapsed().unwrap_or_default()
}

pub fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

pub struct Store {
    pub limits: Limits,
    journal: Journal,
    pub(crate) clusters: HashMap<String, Cluster>,
    /// The cluster and the name of each application, by the digest of its key.
    pub(crate) applications: HashMap<String, (String, String)>,
    pub(crate) totals: Arc<Totals>,
    /// The last task and agent numbers of the clusters that have nothing else to keep.
    pub(crate) numbers: HashMap<String, (u64, u64)>,
}

impl Store {
    pub fn new(limits: Limits, journal: Journal) -> Self {
        Self {
            limits,
            journal,
            clusters: HashMap::new(),
            applications: HashMap::new(),
            totals: Arc::default(),
            numbers: HashMap::new(),
        }
    }

    pub fn open(&mut self, id: &str) -> &mut Cluster {
        self.clusters.entry(id.to_string()).or_insert_with(|| {
            let (next_task, next_agent) = self.numbers.remove(id).unwrap_or_default();

            Cluster {
                next_task,
                next_agent,
                ..Cluster::new(id, &self.journal, &self.totals)
            }
        })
    }

    pub fn get(&self, cluster: &str) -> Option<&Cluster> {
        self.clusters.get(cluster)
    }

    pub fn get_mut(&mut self, cluster: &str) -> Option<&mut Cluster> {
        self.clusters.get_mut(cluster)
    }

    pub(crate) fn total(&self, count: impl Fn(&Cluster) -> usize) -> usize {
        self.clusters.values().map(count).sum()
    }

    pub fn make_room(&mut self, id: &str, extra: u64) -> Result<(), Denied> {
        loop {
            let used = self.get(id).map_or(0, |cluster| cluster.bytes);
            let total = self.totals.bytes();

            debug_assert_eq!(total, self.clusters.values().map(|cluster| cluster.bytes).sum::<u64>());

            let full = if used + extra > self.limits.cluster_bytes {
                "the storage of this cluster is full"
            } else if total + extra > self.limits.total_bytes {
                "the storage of this server is full, try again later"
            } else {
                return Ok(());
            };

            if !self.get_mut(id).is_some_and(|cluster| cluster.release(KEEP_FINISHED)) {
                return Err((StatusCode::INSUFFICIENT_STORAGE, full));
            }
        }
    }
}
