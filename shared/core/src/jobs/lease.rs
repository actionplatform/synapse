use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use sha2::{Digest, Sha256};
use synapse_protocol::{Assignment, Completion, LEASE_SECS};

use super::history::RUNNING;
use super::task::{file_size, Kind, Moment, Status, Task, DISPUTED, LEASED, WAITING};
use super::{LOG_NAME, NOT_LEASED, NO_TASK};
use crate::limits::{Denied, Limits};
use crate::nodes::{yields, Agent, Load, NOT_YOURS, PATIENCE, QUORUM};
use crate::state::{idle, Cluster, Store};

const MAX_OUTCOME: usize = 4096;
/// How long an attempt may be unknown to its node before it counts as one that never arrived.
const ARRIVAL: Duration = Duration::from_secs(20);

fn text(value: &str) -> String {
    value.chars().filter(|letter| *letter != '\0').take(MAX_OUTCOME).collect()
}

fn fingerprint(completion: &Completion) -> Option<[u8; 32]> {
    serde_json::to_vec(completion).ok().map(|text| Sha256::digest(text).into())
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

/// What the nodes run now, and the applications whose tasks wait.
pub(crate) struct Scene {
    loads: HashMap<String, Load>,
    held: HashSet<String>,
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

    /// What a node looks at to choose its next task.
    pub(crate) fn scene(&self) -> Scene {
        Scene {
            loads: self.loads(),
            held: self.held().into_keys().collect(),
        }
    }

    /// The task that a node takes now: the oldest one of the job that waits for its turn the longest. The tasks must be settled.
    pub(crate) fn next_for(&self, agent_id: &str, scene: &Scene) -> Option<u64> {
        let agent = self.agents.get(agent_id)?;
        let load = scene.loads.get(agent_id).copied().unwrap_or_default();

        if agent.paused || !agent.open(load) {
            return None;
        }

        let kinds: Vec<_> = self.tasks.kinds().collect();

        kinds
            .chunk_by(|(one, _), (other, _)| one.needs == other.needs)
            .filter_map(|alike| self.first_for((agent_id, agent, load), scene, alike))
            .min()
            .map(|(_, id)| id)
    }

    /// The turn and the id of the next task that a node takes among some that ask for the same, which come by job.
    fn first_for(
        &self,
        (id, agent, load): (&str, &Agent, Load),
        scene: &Scene,
        alike: &[(&Kind, &BTreeSet<u64>)],
    ) -> Option<(u64, u64)> {
        let (_, first) = alike.first()?;
        let spec = &self.tasks.get(first.first()?)?.spec;
        let waits = spec.application.as_ref().is_some_and(|name| scene.held.contains(name));

        if waits || !agent.accepts(spec) || !agent.powered(spec) || !agent.holds(spec, load) {
            return None;
        }

        let mut left = None;
        let mut leaves = || *left.get_or_insert_with(|| yields(&self.agents, &scene.loads, id, spec, Duration::ZERO));

        let mut ready = |task: &Task| task.claimable() && !task.voted(&agent.key) && (task.waited() >= PATIENCE || !leaves());

        alike
            .iter()
            .filter_map(|(_, tasks)| {
                let (id, task) = tasks.iter().find_map(|id| self.tasks.get_key_value(id).filter(|(_, task)| ready(task)))?;

                Some((self.jobs.turn(&task.spec.job_id), *id))
            })
            .min()
    }

    pub fn claim(&mut self, agent_id: &str) -> Option<Assignment> {
        self.agents.get_mut(agent_id)?.last_seen = Instant::now();
        self.tasks.settle();

        let id = self.next_for(agent_id, &self.scene())?;
        let agent = self.agents.get_mut(agent_id)?;
        let name = agent.request.name.clone();

        agent.started = Some(Instant::now());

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

        self.jobs.served(&spec.job_id);
        self.record_task(id);
        self.offer();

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
            env: spec.env.joined(),
            project: spec.project,
            artifacts: spec.artifacts,
            patch: spec.patch,
            cache: spec.cache,
            max_cpu_millis,
        })
    }

    /// Saves the tasks that an agent runs, with what the agent is now.
    pub(crate) fn record_held(&mut self, agent_id: &str) {
        let held = |task: &Task| matches!(&task.status, Status::Leased { agent, .. } if agent == agent_id);
        let held: Vec<u64> = self.tasks.of(RUNNING).filter(|(_, task)| held(task)).map(|(id, _)| *id).collect();

        for id in held {
            self.record_task(id);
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

        for agent in agents {
            self.tell_lost(agent);
        }
    }

    /// Ends the attempts whose lease is over, and the tasks that no node will finish.
    pub(crate) fn end_lost_attempts(&mut self, limits: &Limits) {
        let now = Instant::now();
        let judging = !self.settling() && !self.agents.is_empty();
        let patience = Duration::from_secs(LEASE_SECS) + limits.grace;
        let mut changed = Vec::new();
        let mut losers = Vec::new();

        let late = |lane: usize, moment: Moment| match moment {
            Moment::Expires(expires) => expires + limits.grace < now,
            Moment::Changed(changed) if lane == DISPUTED => idle(changed) >= patience.min(limits.retention),
            Moment::Changed(changed) => idle(changed) >= limits.retention,
        };

        self.tasks.settle();

        let overdue: BTreeSet<u64> = [LEASED, WAITING, DISPUTED]
            .into_iter()
            .flat_map(|lane| self.tasks.oldest(lane).take_while(move |(moment, _)| late(lane, *moment)))
            .map(|(_, id)| *id)
            .collect();

        for id in overdue {
            let Some(task) = self.tasks.get_mut(&id) else {
                continue;
            };

            match &task.status {
                Status::Leased { agent, expires, .. } if *expires + limits.grace < now => {
                    losers.push(agent.clone());
                    task.lose("lease expired, the node was lost", limits.retry_delay);
                    changed.push(id);
                }
                Status::Pending
                    if judging
                        && task.votes.len() >= QUORUM
                        && idle(task.changed) >= patience
                        && !self.agents.values().any(|agent| {
                            !task.voted(&agent.key) && agent.accepts(&task.spec) && agent.could_hold(&task.spec)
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

        for agent in losers {
            self.tell_lost(&agent);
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

        let not_here = self.not_here(id);
        let task = self.tasks.get_mut(&id).ok_or(not_here)?;

        match &mut task.status {
            Status::Leased {
                agent,
                attempt,
                expires,
            } if agent == agent_id && *attempt == attempt_id => {
                *expires = Instant::now() + Duration::from_secs(LEASE_SECS);
                task.hear();

                Ok(())
            }
            _ => Err(NOT_LEASED),
        }
    }

    /// Queues again an attempt whose assignment did not reach its node, unless the node already spoke of it.
    pub fn give_back(&mut self, agent_id: &str, place: (u64, u64)) {
        let (id, attempt_id) = place;

        let Some(task) = self.tasks.get_mut(&id).filter(|task| task.leased(agent_id, attempt_id) && task.unheard().is_some())
        else {
            return;
        };

        task.give_back();

        self.record_task(id);
        self.recount();
        self.offer();
    }

    /// Queues again the attempts of an agent that it does not run and never spoke of.
    pub fn compare(&mut self, agent_id: &str, running: &[(u64, u64)]) {
        let missing: Vec<(u64, u64)> = self
            .tasks
            .of(RUNNING)
            .filter(|(_, task)| task.unheard().is_some_and(|silence| silence >= ARRIVAL))
            .map(|(id, task)| (*id, u64::from(task.attempts)))
            .filter(|place| !running.contains(place))
            .collect();

        for place in missing {
            self.give_back(agent_id, place);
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
        let task = held.tasks.get(&id).ok_or_else(|| held.not_here(id))?;

        if !held.leased_to(task, key) || !sender.holds(task) {
            return Err(NOT_LEASED);
        }

        let replaced = if name == LOG_NAME { task.live.len() as u64 } else { 0 };

        self.make_room(cluster, file_size(&name, bytes.len() as u64).saturating_sub(replaced))?;

        let held = self.get_mut(cluster).ok_or(NO_TASK)?;
        held.record_file(id, "out", &name, &bytes);

        let task = held.tasks.get_mut(&id).ok_or(NO_TASK)?;

        if name == LOG_NAME {
            task.live = Default::default();
        }

        task.hear();
        task.keep(name, bytes, digest);
        task.wake.notify_waiters();
        held.settle();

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

        let task = held.tasks.get(&id).ok_or_else(|| held.not_here(id))?;

        if !task.leased(agent_id, attempt_id) {
            return Err(NOT_LEASED);
        }

        let growth = task.live.growth(bytes.len());

        self.make_room(cluster, growth)?;

        let held = self.get_mut(cluster).ok_or(NO_TASK)?;
        let task = held.tasks.get_mut(&id).ok_or(NO_TASK)?;

        task.hear();
        task.live.append(offset, bytes);
        task.wake.notify_waiters();
        held.settle();

        Ok(())
    }

    /// Takes the result of an attempt, and moves the workflows that waited for it. The same result sent again changes nothing.
    pub fn complete(&mut self, cluster: &str, key: Option<&str>, id: u64, completion: &Completion) -> Result<(), Denied> {
        let delay = self.limits.retry_delay;
        let held = self.get_mut(cluster).ok_or(NO_TASK)?;

        if !held.owns(key, &completion.agent_id) {
            return Err(NOT_YOURS);
        }

        let not_here = held.not_here(id);
        let task = held.tasks.get_mut(&id).ok_or(not_here)?;

        let sent = fingerprint(completion);

        if !task.leased(&completion.agent_id, completion.attempt_id) {
            return if sent.is_some() && task.settled == sent { Ok(()) } else { Err(NOT_LEASED) };
        }

        task.settled = sent;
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
        self.advance(cluster);

        Ok(())
    }
}
