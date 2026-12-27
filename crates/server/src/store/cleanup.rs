use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime};

use synapse_protocol::LEASE_SECS;

use super::cluster::Cluster;
use super::task::{budget, Status};
use super::trust::QUORUM;
use super::{idle, FORGET_AGENT, FORGET_PAUSED};
use crate::journal::Change;
use crate::limits::Limits;
use crate::placement::{Agent, Load};
use crate::workflow::{job, State};

const MAX_REPLACED: usize = 1000;

impl Cluster {
    /// Forgets the agents, the reputation and the unconfirmed results of a revoked key, and gives the tasks it holds to other nodes.
    pub fn expel(&mut self, key: &str, delay: Duration) {
        let gone: Vec<String> = self.agents.iter().filter(|(_, agent)| agent.key == key).map(|(id, _)| id.clone()).collect();

        self.take_back(&gone, "node revoked", delay);

        let mut changed = Vec::new();

        for (id, task) in &mut self.tasks {
            if !task.finished() && task.voted(key) {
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
        self.notify.notify_waiters();
    }

    /// Queues again the tasks that these agents run.
    fn take_back(&mut self, agents: &[String], reason: &str, delay: Duration) {
        let mut changed = Vec::new();

        for (id, task) in &mut self.tasks {
            if matches!(&task.status, Status::Leased { agent, .. } if agents.contains(agent)) {
                task.lose(reason, delay);
                changed.push(*id);
            }
        }

        for id in changed {
            self.record_task(id);
        }
    }

    /// Takes an agent out of the cluster.
    pub fn part(&mut self, agent_id: &str, reason: &str, delay: Duration) -> Option<Agent> {
        self.take_back(&[agent_id.to_string()], reason, delay);

        let agent = self.agents.remove(agent_id);

        self.recount();
        self.notify.notify_waiters();

        agent
    }

    /// Takes out the agents that the same key or the same device left behind. They stop when they ask for a task.
    pub(super) fn replace(&mut self, key: &str, device: Option<&str>, delay: Duration) -> Vec<Agent> {
        let old: Vec<String> = self
            .agents
            .iter()
            .filter(|(_, agent)| agent.key == key || (device.is_some() && agent.request.device.as_deref() == device))
            .map(|(id, _)| id.clone())
            .collect();

        for id in &old {
            if self.replaced.len() >= MAX_REPLACED {
                self.replaced.pop_front();
            }

            self.replaced.push_back(id.clone());
        }

        old.iter().filter_map(|id| self.part(id, "the node joined again", delay)).collect()
    }

    /// The jobs whose files a stage that has not started will read.
    fn awaited_jobs(&self) -> HashSet<String> {
        self.workflows
            .iter()
            .flat_map(|(id, workflow)| {
                let waiting = workflow.spec.stages.iter().filter(|stage| workflow.state(&stage.name) == State::Waiting);

                waiting.flat_map(|stage| &stage.files_from).map(|need| job(id, need))
            })
            .collect()
    }

    pub(super) fn drop_finished_job(&mut self, age: Duration) -> bool {
        let awaited = self.awaited_jobs();
        let mut jobs: HashMap<&str, (bool, SystemTime)> = HashMap::new();

        for task in self.tasks.values() {
            let entry = jobs.entry(&task.spec.job_id).or_insert((true, task.changed));

            entry.0 &= task.finished();
            entry.1 = entry.1.max(task.changed);
        }

        let oldest = jobs
            .into_iter()
            .filter(|(job, (finished, changed))| *finished && idle(*changed) >= age && !awaited.contains(*job))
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

    /// Drops the unused modules and files that were last used together, longest ago.
    pub(super) fn drop_unused_module(&mut self, age: Duration) -> bool {
        let used: HashSet<&str> = self
            .tasks
            .values()
            .filter(|task| !task.finished() || task.quarantined)
            .map(|task| task.spec.module_sha.as_str())
            .chain(self.needed_files())
            .collect();

        let unused: Vec<(&String, SystemTime)> = self
            .modules
            .iter()
            .filter(|(sha, module)| !used.contains(sha.as_str()) && idle(module.used) >= age)
            .map(|(sha, module)| (sha, module.used))
            .collect();

        let Some(oldest) = unused.iter().map(|(_, used)| *used).min() else {
            return false;
        };

        let gone: HashSet<String> = unused.into_iter().filter(|(_, used)| *used == oldest).map(|(sha, _)| sha.clone()).collect();

        self.modules.retain(|sha, _| !gone.contains(sha));
        self.trust.retain(|(_, module), _| !gone.contains(module));
        self.recount();

        for sha in gone {
            self.journal.record(|| Change::DropModule {
                cluster: self.id.clone(),
                sha,
            });
        }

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
        task.losses = 0;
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
                    task.lose("lease expired, the node was lost", limits.retry_delay);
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
