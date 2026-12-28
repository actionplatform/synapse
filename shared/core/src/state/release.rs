use std::time::{Duration, Instant};

use super::{Cluster, Store};
use crate::limits::Limits;

/// How long what nothing needs may stay after its time, at most.
const SWEEP: Duration = Duration::from_secs(30);

impl Cluster {
    /// Deletes the oldest thing that nothing needs any more, and answers whether there was one.
    pub(crate) fn release(&mut self, age: Duration) -> bool {
        self.drop_finished_job(age) || self.drop_finished_workflow(age) || self.drop_unused_module(age)
    }

    fn sweep(&mut self, retention: Duration, rest: Duration) {
        if self.swept.is_some_and(|swept| swept.elapsed() < SWEEP.min(retention / 4).min(rest)) {
            return;
        }

        self.swept = Some(Instant::now());

        while self.release(retention) {}

        self.send_away(rest);
    }

    fn reap(&mut self, limits: &Limits) {
        self.greet_waiting();
        self.end_lost_attempts(limits);
        self.forget_silent_agents();
        self.sweep(limits.retention, limits.rest);
        self.settle();
    }
}

impl Store {
    /// Deletes something of a cluster, lets the stages that waited for the room start, and answers the bytes it held.
    pub(crate) fn freeing(&mut self, id: &str, delete: impl FnOnce(&mut Cluster)) -> u64 {
        let Some(cluster) = self.get_mut(id) else {
            return 0;
        };

        cluster.recount();

        let before = cluster.bytes;

        delete(cluster);
        cluster.recount();

        let freed = before.saturating_sub(cluster.bytes);

        self.advance(id);

        freed
    }

    /// The bytes that a cluster can still keep, when that is less than a tenth of its storage.
    pub fn storage_left(&self, id: &str) -> Option<u64> {
        let most = self.limits.cluster_bytes;
        let left = most.saturating_sub(self.get(id).map_or(0, |cluster| cluster.bytes));

        (left < most / 10).then_some(left)
    }

    pub fn cluster_ids(&self) -> Vec<String> {
        self.clusters.keys().cloned().collect()
    }

    /// Takes back the tasks of the lost nodes of a cluster, forgets what is too old and offers what became ready.
    pub fn reap_cluster(&mut self, id: &str) {
        let Some(cluster) = self.clusters.get_mut(id) else {
            return;
        };

        cluster.reap(&self.limits);

        self.advance(id);

        let Some(cluster) = self.clusters.get_mut(id) else {
            return;
        };

        cluster.offer();

        if !cluster.empty() {
            return;
        }

        let numbers = (cluster.next_task, cluster.next_agent);

        self.clusters.remove(id);

        if numbers != (0, 0) {
            self.numbers().insert(id.to_string(), numbers);
        }
    }

    #[cfg(test)]
    pub(crate) fn reap(&mut self) {
        for id in self.cluster_ids() {
            self.reap_cluster(&id);
        }
    }
}
