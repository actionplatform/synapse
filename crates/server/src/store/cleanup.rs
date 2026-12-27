use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime};

use synapse_protocol::LEASE_SECS;

use super::cluster::Cluster;
use super::task::{budget, Status};
use super::trust::QUORUM;
use super::{idle, FORGET_AGENT, FORGET_PAUSED};
use crate::journal::Change;
use crate::limits::Limits;
use crate::placement::Load;

impl Cluster {
    /// Forgets the agents, the reputation and the unconfirmed results of a revoked key, and ends the attempts it holds.
    pub fn expel(&mut self, key: &str, delay: Duration) {
        let gone: Vec<String> = self.agents.iter().filter(|(_, agent)| agent.key == key).map(|(id, _)| id.clone()).collect();

        let mut changed = Vec::new();

        for (id, task) in &mut self.tasks {
            if matches!(&task.status, Status::Leased { agent, .. } if gone.contains(agent)) {
                task.outcome = Some("node revoked".into());
                task.log("lost", Some("node revoked"));

                if task.spec.retries.is_some() {
                    task.fail(delay);
                } else {
                    task.set(Status::Failed);
                }

                changed.push(*id);
            } else if !task.finished() && task.voted(key) {
                task.votes.retain(|vote| vote.node != key);
                changed.push(*id);
            }
        }

        for id in changed {
            self.record_task(id);
        }

        self.trust.retain(|(node, _), _| node != key);
        self.journal.record(|| Change::DropTrust {
            cluster: self.id.clone(),
            node: key.to_string(),
        });

        for id in gone {
            self.agents.remove(&id);
        }

        self.recount();
    }

    pub(super) fn drop_finished_job(&mut self, age: Duration) -> bool {
        let mut jobs: HashMap<&str, (bool, SystemTime)> = HashMap::new();

        for task in self.tasks.values() {
            let entry = jobs.entry(&task.spec.job_id).or_insert((true, task.changed));

            entry.0 &= task.finished();
            entry.1 = entry.1.max(task.changed);
        }

        let oldest = jobs
            .into_iter()
            .filter(|(_, (finished, changed))| *finished && idle(*changed) >= age)
            .min_by_key(|(_, (_, changed))| *changed)
            .map(|(job_id, _)| job_id.to_string());

        let Some(job_id) = oldest else {
            return false;
        };

        self.tasks.retain(|_, task| task.spec.job_id != job_id);
        self.jobs.remove(&job_id);
        self.recount();

        self.journal.record(|| Change::DropJob {
            cluster: self.id.clone(),
            job: job_id,
        });

        true
    }

    pub fn drop_finished_workflow(&mut self, age: Duration) -> bool {
        let oldest = self
            .workflows
            .iter()
            .filter(|(_, workflow)| workflow.finished() && idle(workflow.changed) >= age)
            .min_by_key(|(_, workflow)| workflow.changed)
            .map(|(id, _)| id.clone());

        let Some(id) = oldest else {
            return false;
        };

        self.workflows.remove(&id);
        self.recount();

        self.journal.record(|| Change::DropWorkflow {
            cluster: self.id.clone(),
            id,
        });

        true
    }

    pub(super) fn drop_unused_module(&mut self, age: Duration) -> bool {
        let used: HashSet<&str> = self
            .tasks
            .values()
            .filter(|task| !task.finished() || task.quarantined)
            .map(|task| task.spec.module_sha.as_str())
            .collect();

        let oldest = self
            .modules
            .iter()
            .filter(|(sha, module)| !used.contains(sha.as_str()) && idle(module.used) >= age)
            .min_by_key(|(_, module)| module.used)
            .map(|(sha, _)| sha.clone());

        let Some(sha) = oldest else {
            return false;
        };

        self.modules.remove(&sha);
        self.trust.retain(|(_, module), _| *module != sha);
        self.recount();

        self.journal.record(|| Change::DropModule {
            cluster: self.id.clone(),
            sha,
        });

        true
    }

    pub(super) fn release(&mut self, age: Duration) -> bool {
        self.drop_finished_job(age) || self.drop_finished_workflow(age) || self.drop_unused_module(age)
    }

    /// Queues a quarantined task again, with a new set of attempts.
    pub fn free(&mut self, id: u64) -> bool {
        let Some(task) = self.tasks.get_mut(&id).filter(|task| task.quarantined) else {
            return false;
        };

        task.quarantined = false;
        task.votes = Vec::new();
        task.max_attempts = task.attempts + budget(&task.spec);
        task.log("released", None);
        task.requeue(Duration::ZERO);

        self.record_task(id);
        self.recount();
        self.notify.notify_waiters();

        true
    }

    pub(super) fn reap(&mut self, limits: &Limits) {
        let now = Instant::now();
        let judging = !self.settling() && !self.agents.is_empty();
        let patience = Duration::from_secs(LEASE_SECS) + limits.grace;
        let mut changed = Vec::new();

        for (id, task) in &mut self.tasks {
            match task.status {
                Status::Leased { expires, .. } if expires + limits.grace < now => {
                    let outcome = if task.last_attempt() {
                        "lease expired, attempts exhausted"
                    } else {
                        "lease expired, the node was lost"
                    };

                    task.outcome = Some(outcome.into());
                    task.log("lost", Some(outcome));
                    task.fail(limits.retry_delay);
                    changed.push(*id);
                }
                Status::Pending
                    if judging
                        && task.votes.len() >= QUORUM
                        && idle(task.changed) >= patience
                        && !self.agents.values().any(|agent| {
                            !task.voted(&agent.key) && agent.accepts(&task.spec) && agent.holds(&task.spec, Load::default())
                        }) =>
                {
                    task.outcome = Some("two nodes returned different results and no third node can decide".into());
                    task.quarantined = true;
                    task.log("failed", Some("two nodes returned different results and no third node can decide"));
                    task.set(Status::Failed);
                    changed.push(*id);
                }
                Status::Staging | Status::Pending if idle(task.changed) >= limits.retention => {
                    task.outcome = Some("expired before an agent took it".into());
                    task.log("failed", Some("expired before an agent took it"));
                    task.set(Status::Failed);
                    changed.push(*id);
                }
                _ => {}
            }
        }

        for id in changed {
            self.record_task(id);
        }

        let gone: Vec<String> = self
            .agents
            .iter()
            .filter(|(id, agent)| {
                let patience = if agent.paused { FORGET_PAUSED } else { FORGET_AGENT };

                agent.last_seen.elapsed() >= patience && self.running(id) == 0
            })
            .map(|(id, _)| id.clone())
            .collect();

        for id in gone {
            self.agents.remove(&id);
        }

        while self.release(limits.retention) {}

        self.recount();
    }
}
