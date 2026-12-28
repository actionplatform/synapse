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
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::StatusCode;

use crate::journal::Journal;
use crate::limits::{Denied, Limits};
use totals::Amount;

pub use cluster::Cluster;
pub use kept::{Kept, Weighed};
pub use restore::SavedTask;
pub use totals::Totals;

pub(crate) use request::{key, same, sent, Sent, OTHER};
pub(crate) use restore::Holder;

/// What each thing the server keeps costs besides its own bytes.
pub(crate) const ITEM_BYTES: u64 = 1024;
pub(crate) const KEEP_FINISHED: Duration = Duration::from_secs(600);

pub(crate) fn idle(since: SystemTime) -> Duration {
    since.elapsed().unwrap_or_default()
}

pub fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// What the clusters of a server have in common. Its locks are held for one look or one change, and nothing else is locked then.
#[derive(Default)]
struct Common {
    totals: Arc<Totals>,
    /// The cluster and the name of each application, by the digest of its key.
    applications: Mutex<HashMap<String, (String, String)>>,
    /// The last task and agent numbers of the clusters that have nothing else to keep.
    numbers: Mutex<HashMap<String, (u64, u64)>>,
}

fn locked<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Clusters that change under one lock. The stores that were made from one another share the limits of the server.
pub struct Store {
    pub limits: Limits,
    journal: Journal,
    pub(crate) clusters: HashMap<String, Cluster>,
    common: Arc<Common>,
}

impl Store {
    pub fn new(limits: Limits, journal: Journal) -> Self {
        Self {
            limits,
            journal,
            clusters: HashMap::new(),
            common: Arc::default(),
        }
    }

    /// An empty store whose clusters count for the same totals as those of other stores of this process.
    pub fn counting(limits: Limits, journal: Journal, totals: Arc<Totals>) -> Self {
        let common = Common {
            totals,
            ..Common::default()
        };

        Self {
            common: Arc::new(common),
            ..Self::new(limits, journal)
        }
    }

    /// An empty store for other clusters of the same server.
    pub fn beside(&self) -> Self {
        Self {
            limits: self.limits.clone(),
            journal: self.journal.clone(),
            clusters: HashMap::new(),
            common: self.common.clone(),
        }
    }

    /// Gives each cluster a store of its own.
    pub fn split(mut self) -> HashMap<String, Self> {
        let clusters = std::mem::take(&mut self.clusters);

        clusters
            .into_iter()
            .map(|(id, cluster)| {
                let mut store = self.beside();

                store.clusters.insert(id.clone(), cluster);

                (id, store)
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.clusters.is_empty()
    }

    pub(crate) fn applications(&self) -> MutexGuard<'_, HashMap<String, (String, String)>> {
        locked(&self.common.applications)
    }

    pub(crate) fn numbers(&self) -> MutexGuard<'_, HashMap<String, (u64, u64)>> {
        locked(&self.common.numbers)
    }

    pub fn open(&mut self, id: &str) -> &mut Cluster {
        self.clusters.entry(id.to_string()).or_insert_with(|| {
            let mut cluster = Cluster::new(id, &self.journal, &self.common.totals);

            (cluster.next_task, cluster.next_agent) = locked(&self.common.numbers).remove(id).unwrap_or_default();

            cluster
        })
    }

    pub fn get(&self, cluster: &str) -> Option<&Cluster> {
        self.clusters.get(cluster)
    }

    pub fn get_mut(&mut self, cluster: &str) -> Option<&mut Cluster> {
        self.clusters.get_mut(cluster)
    }

    /// Reserves bytes, and deletes old work while they do not fit. The caller settles the cluster when they are here.
    pub fn make_room(&mut self, id: &str, extra: u64) -> Result<(), Denied> {
        loop {
            let used = self.get(id).map_or(0, |cluster| cluster.bytes);

            let full = if used.saturating_add(extra) > self.limits.cluster_bytes {
                "the storage of this cluster is full"
            } else if !self.common.totals.take_bytes(extra, self.limits.total_bytes) {
                "the storage of this server is full, try again later"
            } else {
                self.open(id).reserve(Amount {
                    bytes: extra,
                    ..Amount::default()
                });

                return Ok(());
            };

            if !self.get_mut(id).is_some_and(|cluster| cluster.release(KEEP_FINISHED)) {
                return Err((StatusCode::INSUFFICIENT_STORAGE, full));
            }
        }
    }

    /// Reserves places for tasks, unless the server has too many.
    pub(crate) fn reserve_tasks(&mut self, id: &str, count: usize) -> bool {
        let taken = self.common.totals.take_tasks(count, self.limits.total_tasks);

        if taken {
            self.open(id).reserve(Amount {
                tasks: count as u64,
                ..Amount::default()
            });
        }

        taken
    }

    /// Reserves the place of a node, unless the server has too many.
    pub(crate) fn reserve_node(&mut self, id: &str) -> bool {
        let taken = self.common.totals.take_node(self.limits.total_nodes);

        if taken {
            self.open(id).reserve(Amount {
                nodes: 1,
                ..Amount::default()
            });
        }

        taken
    }
}
