use std::time::Duration;

use super::{Cluster, Store};
use crate::limits::Limits;

impl Cluster {
    /// Deletes the oldest thing that nothing needs any more, and answers whether there was one.
    pub(crate) fn release(&mut self, age: Duration) -> bool {
        self.drop_finished_job(age) || self.drop_finished_workflow(age) || self.drop_unused_module(age)
    }

    fn reap(&mut self, limits: &Limits) {
        self.end_lost_attempts(limits);
        self.forget_silent_agents();

        while self.release(limits.retention) {}

        self.recount();
    }
}

impl Store {
    /// Takes back the tasks of lost nodes and forgets what is too old.
    pub fn reap(&mut self) {
        for cluster in self.clusters.values_mut() {
            cluster.reap(&self.limits);
        }

        self.advance_all();

        self.clusters.retain(|_, cluster| !cluster.empty());
    }
}
