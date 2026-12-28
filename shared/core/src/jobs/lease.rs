use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use synapse_protocol::{Assignment, Completion, NewTask, LEASE_SECS};

use super::history::{PENDING, RUNNING};
use super::task::{file_size, Status, Task};
use super::{LOG_NAME, NOT_LEASED, NO_TASK};
use crate::limits::{Denied, Limits};
use crate::nodes::{yields, Load, NOT_YOURS, QUORUM};
use crate::state::{idle, Cluster, Store};

const MAX_OUTCOME: usize = 4096;

fn text(value: &str) -> String {
    value.chars().filter(|letter| *letter != '\0').take(MAX_OUTCOME).collect()
}

/// The attempt that sends an output. Older agents do not name it.
#[derive(Default)]
pub struct Sender {
    pub agent_id: Option<String>,
    pub attempt_id: Option<u64>,
}

impl Sender {
    fn holds(&self, task: &Task) -> bool {
        let Status::Leased { agent, attempt, .. } = &task.status else {
            return false;
        };

        self.agent_id.as_ref().is_none_or(|id| id == agent) && self.attempt_id.is_none_or(|id| id == *attempt)
    }
}

impl Cluster {
    pub fn running(&self, agent_id: &str) -> usize {
        let held = |task: &Task| matches!(&task.status, Status::Leased { agent, .. } if agent == agent_id);

        self.tasks.of(RUNNING).filter(|(_, task)| held(task)).count()
    }

    pub fn leased_to(&self, task: &Task, key: &str) -> bool {
        matches!(&task.status, Status::Leased { agent, .. } if self.owns(Some(key), agent))
    }

    pub(crate) fn loads(&self) -> HashMap<String, Load> {
        let mut loads: HashMap<String, Load> = HashMap::new();

        for (_, task) in self.tasks.of(RUNNING) {
            if let Status::Leased { agent, .. } = &task.status {
                loads.entry(agent.clone()).or_default().add(&task.spec);
            }
        }

        loads
    }

    pub fn claim(&mut self, agent_id: &str) -> Option<Assignment> {
        self.agents.get_mut(agent_id)?.last_seen = Instant::now();
        self.tasks.settle();

        let agent = &self.agents[agent_id];

        let loads = self.loads();
        let load = loads.get(agent_id).copied().unwrap_or_default();

        if agent.paused || !agent.open(load) {
            return None;
        }

        let name = agent.request.name.clone();

        let held = self.held();
        let waits = |spec: &NewTask| spec.application.as_ref().is_some_and(|name| held.contains_key(name));

        let ready = |task: &Task| {
            task.claimable()
                && !waits(&task.spec)
                && !task.voted(&agent.key)
                && agent.accepts(&task.spec)
                && agent.powered(&task.spec)
                && agent.holds(&task.spec, load)
                && !yields(&self.agents, &loads, agent_id, &task.spec, task.waited())
        };

        let id = self.tasks.of(PENDING).find(|(_, task)| ready(task)).map(|(id, _)| *id)?;
        let task = self.tasks.get_mut(&id)?;

        task.attempts += 1;
        task.retry_at = None;
        task.started.get_or_insert_with(SystemTime::now);
        task.push_event("started", Some(name), None);

        let attempt = task.attempts as u64;

        task.set(Status::Leased {
            agent: agent_id.to_string(),
            attempt,
            expires: Instant::now() + Duration::from_secs(LEASE_SECS),
        });

        let spec = task.spec.clone();
        let limited = spec.application.as_ref().and_then(|name| self.applications.get(name));
        let max_cpu_millis = limited.and_then(|application| application.rules.max_cpu_millis).map(|most| match spec.cpu_millis {
            0 => most,
            reserved => reserved.min(most),
        });

        self.record_task(id);

        Some(Assignment {
            task_id: id,
            attempt_id: attempt,
            module_sha: spec.module_sha,
            args: spec.args,
            input_names: spec.input_names,
            limits: spec.limits,
            command: spec.command,
            image: spec.image,
            shell: spec.shell,
            env: spec.env,
            project: spec.project,
            artifacts: spec.artifacts,
            patch: spec.patch,
            cache: spec.cache,
            max_cpu_millis,
        })
    }

    /// Wakes the nodes that wait for a task, unless no task waits for a node.
    fn offer(&self) {
        if self.tasks.of(PENDING).next().is_some() {
            self.notify.notify_waiters();
        }
    }

    /// Queues again the tasks that these agents run.
    pub(crate) fn take_back(&mut self, agents: &[String], reason: &str, delay: Duration) {
        let held = |task: &Task| matches!(&task.status, Status::Leased { agent, .. } if agents.contains(agent));
        let lost: Vec<u64> = self.tasks.of(RUNNING).filter(|(_, task)| held(task)).map(|(id, _)| *id).collect();

        for id in lost {
            if let Some(task) = self.tasks.get_mut(&id) {
                task.lose(reason, delay);
            }

            self.record_task(id);
        }
    }

    /// Ends the attempts whose lease is over, and the tasks that no node will finish.
    pub(crate) fn end_lost_attempts(&mut self, limits: &Limits) {
        let now = Instant::now();
        let judging = !self.settling() && !self.agents.is_empty();
        let patience = Duration::from_secs(LEASE_SECS) + limits.grace;
        let mut changed = Vec::new();

        let late = |task: &Task| match task.status {
            Status::Leased { expires, .. } => expires + limits.grace < now,
            Status::Staging | Status::Pending => idle(task.changed) >= patience.min(limits.retention),
            Status::Done | Status::Failed => false,
        };

        let overdue: Vec<u64> = self.tasks.iter().filter(|(_, task)| late(task)).map(|(id, _)| *id).collect();

        for id in overdue {
            let Some(task) = self.tasks.get_mut(&id) else {
                continue;
            };

            match task.status {
                Status::Leased { expires, .. } if expires + limits.grace < now => {
                    task.lose("lease expired, the node was lost", limits.retry_delay);
                    changed.push(id);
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
                    changed.push(id);
                }
                Status::Staging | Status::Pending if idle(task.changed) >= limits.retention => {
                    task.outcome = Some("expired before an agent took it".into());
                    task.log("failed", Some("expired before an agent took it"));
                    task.set(Status::Failed);
                    changed.push(id);
                }
                _ => {}
            }
        }

        for id in changed {
            self.record_task(id);
        }
    }

    /// Keeps the lease of an attempt for as long as its node goes on answering.
    pub fn beat(&mut self, id: u64, key: Option<&str>, agent_id: &str, attempt_id: u64) -> Result<(), Denied> {
        if !self.owns(key, agent_id) {
            return Err(NOT_YOURS);
        }

        if let Some(agent) = self.agents.get_mut(agent_id) {
            agent.last_seen = Instant::now();
        }

        match &mut self.tasks.get_mut(&id).ok_or(NO_TASK)?.status {
            Status::Leased {
                agent,
                attempt,
                expires,
            } if agent == agent_id && *attempt == attempt_id => {
                *expires = Instant::now() + Duration::from_secs(LEASE_SECS);

                Ok(())
            }
            _ => Err(NOT_LEASED),
        }
    }

    /// Whether an attempt of an agent still counts.
    pub fn counts(&self, id: u64, agent_id: &str, attempt_id: u64) -> bool {
        self.tasks.get(&id).is_some_and(|task| task.leased(agent_id, attempt_id))
    }

    /// Whether something will compare or pass on an output, which then needs its digest.
    pub fn compares(&self, id: u64, name: &str) -> bool {
        self.tasks.get(&id).is_some_and(|task| task.spec.validate || (task.spec.command.is_some() && name != LOG_NAME))
    }
}

impl Store {
    pub fn put_output(
        &mut self,
        cluster: &str,
        key: &str,
        id: u64,
        sender: &Sender,
        (name, bytes, digest): (String, Bytes, Option<String>),
    ) -> Result<(), Denied> {
        let held = self.get(cluster).ok_or(NO_TASK)?;
        let task = held.tasks.get(&id).ok_or(NO_TASK)?;

        if !held.leased_to(task, key) || !sender.holds(task) {
            return Err(NOT_LEASED);
        }

        let replaced = if name == LOG_NAME { task.live.len() as u64 } else { 0 };

        self.make_room(cluster, file_size(&name, &bytes).saturating_sub(replaced))?;

        let held = self.get_mut(cluster).ok_or(NO_TASK)?;
        held.record_file(id, "out", &name, &bytes);

        let task = held.tasks.get_mut(&id).ok_or(NO_TASK)?;

        if name == LOG_NAME {
            task.live = Default::default();
        }

        task.keep(name, bytes, digest);
        held.recount();
        held.readers.wake.notify_waiters();

        Ok(())
    }

    /// Adds what a running attempt printed to its log.
    pub fn append_log(
        &mut self,
        cluster: &str,
        key: Option<&str>,
        id: u64,
        (agent_id, attempt_id): (&str, u64),
        (offset, bytes): (u64, &[u8]),
    ) -> Result<(), Denied> {
        let held = self.get(cluster).ok_or(NO_TASK)?;

        if !held.owns(key, agent_id) {
            return Err(NOT_YOURS);
        }

        let task = held.tasks.get(&id).ok_or(NO_TASK)?;

        if !task.leased(agent_id, attempt_id) {
            return Err(NOT_LEASED);
        }

        let growth = task.live.growth(bytes.len());

        self.make_room(cluster, growth)?;

        let held = self.get_mut(cluster).ok_or(NO_TASK)?;
        let task = held.tasks.get_mut(&id).ok_or(NO_TASK)?;

        task.live.append(offset, bytes);
        held.recount();
        held.readers.wake.notify_waiters();

        Ok(())
    }

    /// Takes the result of an attempt, and moves the workflows that waited for it.
    pub fn complete(&mut self, cluster: &str, key: Option<&str>, id: u64, completion: &Completion) -> Result<(), Denied> {
        let delay = self.limits.retry_delay;
        let held = self.get_mut(cluster).ok_or(NO_TASK)?;

        if !held.owns(key, &completion.agent_id) {
            return Err(NOT_YOURS);
        }

        let task = held.tasks.get_mut(&id).ok_or(NO_TASK)?;

        if !task.leased(&completion.agent_id, completion.attempt_id) {
            return Err(NOT_LEASED);
        }

        task.outcome = Some(text(&completion.outcome));
        task.elapsed_ms = Some(completion.elapsed_ms);

        if let Some(agent) = held.agents.get_mut(&completion.agent_id) {
            task.agent = Some(text(&agent.request.name));
            agent.last_seen = Instant::now();
            agent.completed += u64::from(completion.completed);
        }

        if completion.completed {
            held.accept(id, key.unwrap_or_default());
        } else {
            task.log("failed", Some(&text(&completion.outcome)));
            task.fail(delay);
        }

        held.record_task(id);
        held.recount();
        held.offer();
        held.readers.wake.notify_waiters();
        self.advance(cluster);

        Ok(())
    }
}
