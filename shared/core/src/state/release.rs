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

    fn sweep(&mut self, retention: Duration) {
        if self.swept.is_some_and(|swept| swept.elapsed() < SWEEP.min(retention / 4)) {
            return;
        }

        self.swept = Some(Instant::now());

        while self.release(retention) {}
    }

    fn reap(&mut self, limits: &Limits) {
        self.greet_waiting();
        self.end_lost_attempts(limits);
        self.forget_silent_agents();
        self.sweep(limits.retention);
        self.recount();
    }
}

impl Store {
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
            self.numbers.insert(id.to_string(), numbers);
        }
    }

    #[cfg(test)]
    pub(crate) fn reap(&mut self) {
        for id in self.cluster_ids() {
            self.reap_cluster(&id);
        }
    }
}
