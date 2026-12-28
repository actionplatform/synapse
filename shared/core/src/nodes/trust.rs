use std::time::Duration;

use synapse_protocol::Reputation;

use crate::jobs::{chance, Status, Vote};
use crate::journal::Change;
use crate::state::Cluster;

pub const QUORUM: usize = 2;
pub const MAX_RESULTS: usize = 3;
pub const TRUSTED: u64 = 10;

#[derive(Default)]
pub(crate) struct Trust {
    pub(crate) valid: u64,
    pub(crate) invalid: u64,
}

/// Decides if the first result of a node is final. A node with a short record never gets this, and a trusted one
/// is still checked at random, less often as its record grows.
pub(crate) fn spared(valid: u64) -> bool {
    valid >= TRUSTED && chance() >= 1.0 / valid as f64
}

impl Cluster {
    /// Takes the outputs of a successful attempt. The task is done, or goes on to another node that must confirm them.
    pub fn accept(&mut self, id: u64, node: &str) {
        let Some(task) = self.tasks.get_mut(&id) else {
            return;
        };

        task.log("finished", None);

        if !task.spec.validate {
            task.set(Status::Done);

            return;
        }

        let module = task.spec.module_sha.clone();
        let digest = task.digest();
        let alone = task.votes.is_empty();
        let confirmed = task.votes.iter().any(|vote| vote.digest == digest);

        task.votes.push(Vote {
            node: node.to_string(),
            digest: digest.clone(),
        });

        if confirmed {
            task.set(Status::Done);

            for vote in task.votes.clone() {
                self.judge(&vote.node, &module, vote.digest == digest);
            }

            return;
        }

        let valid = self.trust.get(node).and_then(|modules| modules.get(&module)).map_or(0, |trust| trust.valid);

        if alone && spared(valid) {
            task.set(Status::Done);
        } else if task.votes.len() >= MAX_RESULTS {
            task.outcome = Some("three nodes returned three different results".into());
            task.quarantined = true;
            task.log("failed", Some("three nodes returned three different results"));
            task.set(Status::Failed);
        } else {
            task.outcome = Some("waiting for another node to confirm the result".into());
            task.max_attempts += 1;
            task.log("queued", Some("waiting for another node to confirm the result"));
            task.requeue(Duration::ZERO);
        }
    }

    fn judge(&mut self, node: &str, module: &str, valid: bool) {
        let trust = self.trust.entry(node.to_string()).or_default().entry(module.to_string()).or_default();

        if valid {
            trust.valid += 1;
        } else {
            trust.valid = 0;
            trust.invalid += 1;
        }

        let (valid, invalid) = (trust.valid, trust.invalid);

        self.journal.record(|| Change::Trust {
            cluster: self.id.clone(),
            node: node.to_string(),
            module: module.to_string(),
            valid,
            invalid,
        });
    }

    pub fn reputation(&self, node: &str) -> Vec<Reputation> {
        let mut list: Vec<Reputation> = self
            .trust
            .get(node)
            .into_iter()
            .flatten()
            .map(|(module, trust)| Reputation {
                module_sha: module.clone(),
                valid: trust.valid,
                invalid: trust.invalid,
            })
            .collect();

        list.sort_by(|a, b| a.module_sha.cmp(&b.module_sha));

        list
    }
}
