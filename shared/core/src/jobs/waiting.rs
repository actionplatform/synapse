use std::time::Duration;

use super::{PENDING, RUNNING};
use crate::state::Cluster;

/// The work of some clusters together.
#[derive(Default, Debug, PartialEq)]
pub struct Queue {
    pub nodes: usize,
    pub pending: usize,
    pub running: usize,
    /// How long the oldest task that a node may take has been waiting.
    pub oldest: Duration,
}

impl Queue {
    pub fn add(&mut self, cluster: &Cluster) {
        self.nodes += cluster.agents.len();
        self.running += cluster.tasks.of(RUNNING).count();

        for (_, task) in cluster.tasks.of(PENDING) {
            self.pending += 1;

            if task.claimable() {
                self.oldest = self.oldest.max(task.waited());
            }
        }
    }
}
