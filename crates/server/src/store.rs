use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use axum::http::StatusCode;
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use synapse_protocol::{
    Assignment, JobInfo, NewTask, NodeLacks, RegisterRequest, Reputation, TaskDetail, TaskEvent, TaskInfo, LEASE_SECS, MAX_RETRIES,
};
use tokio::sync::Notify;

use crate::history::{self, millis, Jobs, TaskPage, TaskQuery};
use crate::journal::{Change, Journal};
use crate::limits::{Denied, Limits};
use crate::live::LiveLog;
use crate::placement::{yields, Agent, Load, NO_CPU, NO_MEMORY, NO_NODE, NO_PAIR};
use crate::usage::Meter;
use crate::workflow::Workflow;

const MODULE_RETRIES: u32 = 2;
pub const QUORUM: usize = 2;
pub const MAX_RESULTS: usize = 3;
pub const TRUSTED: u64 = 10;
pub const LOG_NAME: &str = "output.log";

const MAX_DELAY: Duration = Duration::from_secs(60);
const ITEM_BYTES: u64 = 1024;
const TEXT_BYTES: u64 = 64;
const MAX_EVENTS: usize = 32;
const MAX_DETAIL: usize = 256;
const REPLACE_SECS: u64 = 3;
const FORGET_AGENT: Duration = Duration::from_secs(600);
/// A paused phone sleeps, and reports about every 15 minutes.
pub const FORGET_PAUSED: Duration = Duration::from_secs(3600);
pub const KEEP_FINISHED: Duration = Duration::from_secs(600);
const SETTLE: Duration = Duration::from_secs(60);

pub fn idle(since: SystemTime) -> Duration {
    since.elapsed().unwrap_or_default()
}

/// A number from 0 to 1 that nobody can predict.
fn chance() -> f64 {
    f64::from(OsRng.next_u32()) / f64::from(u32::MAX)
}

/// Decides if the first result of a node is final. A node with a short record never gets this, and a trusted one
/// is still checked at random, less often as its record grows.
fn spared(valid: u64) -> bool {
    valid >= TRUSTED && chance() >= 1.0 / valid as f64
}

/// Doubles the delay on each failure, then takes a random part of its second half.
fn backoff(delay: Duration, failures: u32) -> Duration {
    let full = delay.saturating_mul(1 << failures.saturating_sub(1).min(16)).min(MAX_DELAY);

    full.mul_f64(0.5 + chance() / 2.0)
}

/// The digest of the result of one node.
#[derive(Serialize, Deserialize, Clone)]
struct Vote {
    node: String,
    digest: String,
}

#[derive(Default)]
struct Trust {
    valid: u64,
    invalid: u64,
}

pub enum Status {
    Staging,
    Pending,
    Leased {
        agent: String,
        attempt: u64,
        expires: Instant,
    },
    Done,
    Failed,
}

impl Status {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Staging => "staging",
            Self::Pending => "pending",
            Self::Leased { .. } => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    fn bucket(&self) -> usize {
        match self {
            Self::Staging => history::STAGING,
            Self::Pending => history::PENDING,
            Self::Leased { .. } => history::RUNNING,
            Self::Done => history::DONE,
            Self::Failed => history::FAILED,
        }
    }
}

/// The memory a specification takes. Each text of its lists costs more than the bytes the client sent.
fn spec_size(spec: &NewTask, sent: u64) -> u64 {
    let texts = spec.args.len() + spec.input_names.len() + spec.runs_on.len() + spec.avoid.len() + spec.tolerates.len() + 2 * spec.env.len();

    sent + TEXT_BYTES * texts as u64
}

/// The attempts a task gets when it is sent, and again each time it is released.
fn budget(spec: &NewTask) -> u32 {
    1 + spec.retries.unwrap_or(if spec.command.is_some() { 0 } else { MODULE_RETRIES })
}

pub struct SavedTask {
    pub spec: String,
    pub status: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub retry_at: Option<SystemTime>,
    pub quarantined: bool,
    pub votes: String,
    pub node: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub outcome: Option<String>,
    pub changed: SystemTime,
    pub started: Option<SystemTime>,
    pub events: String,
}

pub struct Task {
    pub spec: NewTask,
    pub inputs: HashMap<String, Bytes>,
    pub outputs: HashMap<String, Bytes>,
    pub live: LiveLog,
    pub status: Status,
    pub attempts: u32,
    pub agent: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub outcome: Option<String>,
    max_attempts: u32,
    retry_at: Option<SystemTime>,
    quarantined: bool,
    votes: Vec<Vote>,
    digests: BTreeMap<String, String>,
    spec_bytes: u64,
    changed: SystemTime,
    started: Option<SystemTime>,
    counted: Option<usize>,
    events: Vec<TaskEvent>,
}

impl Task {
    fn new(spec: NewTask, sent: u64) -> Self {
        Self {
            spec_bytes: spec_size(&spec, sent),
            max_attempts: budget(&spec),
            retry_at: None,
            quarantined: false,
            votes: Vec::new(),
            digests: BTreeMap::new(),
            spec,
            inputs: HashMap::new(),
            outputs: HashMap::new(),
            live: LiveLog::default(),
            status: Status::Staging,
            attempts: 0,
            agent: None,
            elapsed_ms: None,
            outcome: None,
            changed: SystemTime::now(),
            started: None,
            counted: None,
            events: Vec::new(),
        }
    }

    /// Adds an event. It belongs to the node of the attempt in progress, if there is one.
    pub fn log(&mut self, kind: &str, detail: Option<&str>) {
        let node = self.events.last().filter(|event| event.kind == "started").and_then(|event| event.node.clone());

        self.push_event(kind, node, detail);
    }

    fn push_event(&mut self, kind: &str, node: Option<String>, detail: Option<&str>) {
        if self.events.len() >= MAX_EVENTS {
            self.events.remove(0);
        }

        self.events.push(TaskEvent {
            at_ms: millis(SystemTime::now()),
            kind: kind.into(),
            node,
            detail: detail.map(|detail| detail.chars().take(MAX_DETAIL).collect()),
        });
    }

    fn events_json(&self) -> String {
        serde_json::to_string(&self.events).unwrap_or_else(|_| "[]".into())
    }

    pub fn finished(&self) -> bool {
        matches!(self.status, Status::Done | Status::Failed)
    }

    pub fn failed(&self) -> bool {
        matches!(self.status, Status::Failed)
    }

    pub fn set(&mut self, status: Status) {
        self.status = status;
        self.changed = SystemTime::now();

        if self.finished() && !self.quarantined {
            self.inputs = HashMap::new();
        }
    }

    fn requeue(&mut self, wait: Duration) {
        self.outputs = HashMap::new();
        self.digests = BTreeMap::new();
        self.live = LiveLog::default();
        self.retry_at = (!wait.is_zero()).then(|| SystemTime::now() + wait);
        self.set(Status::Pending);
    }

    fn last_attempt(&self) -> bool {
        self.attempts >= self.max_attempts
    }

    /// Ends an attempt without a result. The task waits for the next one, or is set aside after the last.
    pub fn fail(&mut self, delay: Duration) {
        if self.last_attempt() {
            self.quarantined = self.spec.command.is_none() || self.max_attempts > 1;
            self.set(Status::Failed);

            return;
        }

        let failures = (self.attempts + budget(&self.spec)).saturating_sub(self.max_attempts);

        self.requeue(backoff(delay, failures));
    }

    /// Keeps an output. Its digest is needed only when the task is validated.
    pub fn keep(&mut self, name: String, bytes: Bytes, digest: Option<String>) {
        if let Some(digest) = digest {
            self.digests.insert(name.clone(), digest);
        }

        self.outputs.insert(name, bytes);
    }

    fn digest(&self) -> String {
        let mut all = Sha256::new();

        for (name, digest) in &self.digests {
            all.update((name.len() as u64).to_be_bytes());
            all.update(name);
            all.update(digest);
        }

        hex::encode(all.finalize())
    }

    fn voted(&self, node: &str) -> bool {
        self.votes.iter().any(|vote| vote.node == node)
    }

    fn waiting(&self) -> Option<Duration> {
        self.retry_at?.duration_since(SystemTime::now()).ok()
    }

    /// How long the task has been ready for a node.
    fn waited(&self) -> Duration {
        idle(self.retry_at.unwrap_or(self.changed))
    }

    fn claimable(&self) -> bool {
        matches!(self.status, Status::Pending) && self.waiting().is_none()
    }

    fn size(&self) -> u64 {
        let files: u64 = self
            .inputs
            .iter()
            .chain(&self.outputs)
            .map(|(name, bytes)| file_size(name, bytes))
            .sum();

        let events: u64 = self
            .events
            .iter()
            .map(|event| {
                let texts = event.node.as_ref().map_or(0, String::len) + event.detail.as_ref().map_or(0, String::len);

                TEXT_BYTES + texts as u64
            })
            .sum();

        ITEM_BYTES + self.spec_bytes + files + events + self.live.len() as u64 + self.outcome.as_ref().map_or(0, |outcome| outcome.len() as u64)
    }
}

pub fn file_size(name: &str, bytes: &Bytes) -> u64 {
    ITEM_BYTES + name.len() as u64 + bytes.len() as u64
}

struct Module {
    bytes: Bytes,
    used: SystemTime,
}

#[derive(Default)]
pub struct Cluster {
    pub id: String,
    pub journal: Journal,
    next_task: u64,
    next_agent: u64,
    pub tasks: BTreeMap<u64, Task>,
    pub agents: HashMap<String, Agent>,
    modules: HashMap<String, Module>,
    trust: HashMap<(String, String), Trust>,
    settles: Option<Instant>,
    pub bytes: u64,
    pub notify: Arc<Notify>,
    pub jobs: Jobs,
    pub workflows: HashMap<String, Workflow>,
}

impl Cluster {
    fn new(id: &str, journal: &Journal) -> Self {
        Self {
            id: id.to_string(),
            journal: journal.clone(),
            ..Self::default()
        }
    }

    fn count(&mut self, id: u64) {
        let Some(task) = self.tasks.get_mut(&id) else {
            return;
        };

        let bucket = task.status.bucket();
        let before = task.counted.replace(bucket);

        self.jobs.moved(&task.spec.job_id, before, bucket, task.started.map(millis), millis(task.changed));
    }

    /// Call after every change of the state of a task: it keeps the totals of its job.
    pub fn record_task(&mut self, id: u64) {
        self.count(id);

        if self.tasks.contains_key(&id) {
            self.journal.record(|| Change::Together(self.task_change(id).into_iter().collect()));
        }
    }

    pub fn task_change(&self, id: u64) -> Option<Change> {
        self.tasks.get(&id).map(|task| Change::Task {
            cluster: self.id.clone(),
            id,
            status: task.status.label(),
            attempts: task.attempts,
            max_attempts: task.max_attempts,
            retry_at: task.retry_at,
            quarantined: task.quarantined,
            votes: serde_json::to_string(&task.votes).unwrap_or_else(|_| "[]".into()),
            node: task.agent.clone(),
            elapsed_ms: task.elapsed_ms,
            outcome: task.outcome.clone(),
            changed: task.changed,
            started: task.started,
            events: task.events_json(),
        })
    }

    pub fn new_task_change(&self, id: u64) -> Option<Change> {
        self.tasks.get(&id).map(|task| Change::NewTask {
            cluster: self.id.clone(),
            id,
            job: task.spec.job_id.clone(),
            spec: serde_json::to_string(&task.spec).unwrap_or_default(),
            status: task.status.label(),
            max_attempts: task.max_attempts,
            changed: task.changed,
            events: task.events_json(),
        })
    }

    /// Ends the open tasks of a job. An agent that still runs one loses its lease.
    pub fn cancel_job(&mut self, job: &str) -> Vec<u64> {
        let ids: Vec<u64> = self.jobs.get(job).map_or_else(Vec::new, |stat| stat.tasks.iter().copied().collect());
        let mut cancelled = Vec::new();

        for id in ids {
            let Some(task) = self.tasks.get_mut(&id).filter(|task| !task.finished()) else {
                continue;
            };

            task.outcome = Some("cancelled".into());
            task.retry_at = None;
            task.log("cancelled", None);
            task.set(Status::Failed);

            self.count(id);
            cancelled.push(id);
        }

        cancelled
    }

    pub fn record_file(&self, task: u64, direction: &'static str, name: &str, bytes: &Bytes) {
        self.journal.record(|| Change::File {
            cluster: self.id.clone(),
            task,
            direction,
            name: name.to_string(),
            bytes: bytes.clone(),
        });
    }

    fn use_module(&mut self, sha: &str) -> bool {
        let Some(module) = self.modules.get_mut(sha) else {
            return false;
        };

        let used = SystemTime::now();
        module.used = used;

        self.journal.record(|| Change::UseModule {
            cluster: self.id.clone(),
            sha: sha.to_string(),
            used,
        });

        true
    }

    pub fn recount(&mut self) {
        let modules: u64 = self.modules.values().map(|module| ITEM_BYTES + module.bytes.len() as u64).sum();

        let workflows: u64 = self.workflows.values().map(|workflow| ITEM_BYTES + workflow.size()).sum();

        self.bytes = modules + workflows + self.tasks.values().map(Task::size).sum::<u64>();
    }

    pub fn running(&self, agent_id: &str) -> usize {
        self.tasks
            .values()
            .filter(|task| matches!(&task.status, Status::Leased { agent, .. } if agent == agent_id))
            .count()
    }

    pub fn owns(&self, key: Option<&str>, agent_id: &str) -> bool {
        self.agents.get(agent_id).is_some_and(|agent| key == Some(agent.key.as_str()))
    }

    pub fn leased_to(&self, task: &Task, key: &str) -> bool {
        matches!(&task.status, Status::Leased { agent, .. } if self.owns(Some(key), agent))
    }

    pub fn module(&self, sha: &str, key: Option<&str>) -> Option<Bytes> {
        let allowed = key.is_none_or(|key| {
            self.tasks
                .values()
                .any(|task| task.spec.command.is_none() && task.spec.module_sha == sha && self.leased_to(task, key))
        });

        self.modules.get(sha).filter(|_| allowed).map(|module| module.bytes.clone())
    }

    fn loads(&self) -> HashMap<String, Load> {
        let mut loads: HashMap<String, Load> = HashMap::new();

        for task in self.tasks.values() {
            if let Status::Leased { agent, .. } = &task.status {
                loads.entry(agent.clone()).or_default().add(&task.spec);
            }
        }

        loads
    }

    pub fn claim(&mut self, agent_id: &str) -> Option<Assignment> {
        self.agents.get_mut(agent_id)?.last_seen = Instant::now();

        let agent = &self.agents[agent_id];

        if agent.drained || agent.paused {
            return None;
        }

        let loads = self.loads();
        let load = loads.get(agent_id).copied().unwrap_or_default();
        let name = agent.request.name.clone();

        let (id, task) = self.tasks.iter_mut().find(|(_, task)| {
            task.claimable()
                && !task.voted(&agent.key)
                && agent.accepts(&task.spec)
                && agent.powered(&task.spec)
                && agent.holds(&task.spec, load)
                && !yields(&self.agents, &loads, agent_id, &task.spec, task.waited())
        })?;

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

        let id = *id;
        let spec = task.spec.clone();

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
        })
    }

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

        let valid = self.trust.get(&(node.to_string(), module)).map_or(0, |trust| trust.valid);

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
        let trust = self.trust.entry((node.to_string(), module.to_string())).or_default();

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
            .iter()
            .filter(|((known, _), _)| known == node)
            .map(|((_, module), trust)| Reputation {
                module_sha: module.clone(),
                valid: trust.valid,
                invalid: trust.invalid,
            })
            .collect();

        list.sort_by(|a, b| a.module_sha.cmp(&b.module_sha));

        list
    }

    fn settling(&self) -> bool {
        self.settles.is_some_and(|settles| Instant::now() < settles)
    }

    /// Refuses a task that no known node can run. A cluster without nodes accepts any task, and so does one
    /// restored a moment ago, because its nodes are still coming back.
    pub fn place(&self, spec: &NewTask) -> Result<(), Denied> {
        if spec.wait_for_node || self.settling() || self.agents.is_empty() {
            return Ok(());
        }

        let mut accepting = self.agents.values().filter(|agent| agent.accepts(spec)).peekable();

        if accepting.peek().is_none() {
            return Err(NO_NODE);
        }

        let empty = Load::default();
        let mut roomy = accepting.filter(|agent| agent.has_memory(spec, empty)).peekable();

        if roomy.peek().is_none() {
            return Err(NO_MEMORY);
        }

        let able: HashSet<&str> = roomy.filter(|agent| agent.holds(spec, empty)).map(|agent| agent.key.as_str()).collect();

        if able.is_empty() {
            return Err(NO_CPU);
        }

        if spec.validate && able.len() < QUORUM {
            return Err(NO_PAIR);
        }

        Ok(())
    }

    pub fn drain(&mut self, key: &str, drained: bool) {
        for agent in self.agents.values_mut().filter(|agent| agent.key == key) {
            agent.drained = drained;
        }

        self.notify.notify_waiters();
    }

    /// Forgets the agents, the reputation and the unconfirmed results of a revoked key, and ends the attempts it holds.
    pub fn expel(&mut self, key: &str, delay: Duration) {
        let gone: Vec<String> = self
            .agents
            .iter()
            .filter(|(_, agent)| agent.key == key)
            .map(|(id, _)| id.clone())
            .collect();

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

    fn drop_finished_job(&mut self, age: Duration) -> bool {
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

    fn drop_unused_module(&mut self, age: Duration) -> bool {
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

    fn release(&mut self, age: Duration) -> bool {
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

    fn reap(&mut self, limits: &Limits) {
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

    fn empty(&self) -> bool {
        self.tasks.is_empty() && self.agents.is_empty() && self.modules.is_empty() && self.workflows.is_empty()
    }

    pub fn job_info(&self, id: &str) -> JobInfo {
        let mut info = JobInfo {
            job_id: id.to_string(),
            total: 0,
            staging: 0,
            pending: 0,
            running: 0,
            done: 0,
            failed: 0,
            tasks: Vec::new(),
        };

        for (task_id, task) in self.tasks.iter().filter(|(_, task)| task.spec.job_id == id) {
            info.total += 1;

            let count = match task.status {
                Status::Staging => &mut info.staging,
                Status::Pending => &mut info.pending,
                Status::Leased { .. } => &mut info.running,
                Status::Done => &mut info.done,
                Status::Failed => &mut info.failed,
            };

            *count += 1;

            info.tasks.push(task_info(*task_id, task));
        }

        info
    }

    fn node_of(&self, task: &Task) -> Option<String> {
        match &task.status {
            Status::Leased { agent, .. } => self.agents.get(agent).map(|agent| agent.request.name.clone()),
            _ => task.agent.clone(),
        }
    }

    pub fn ran_on(&self, job: &history::JobStat, node: &str) -> bool {
        job.tasks
            .iter()
            .filter_map(|id| self.tasks.get(id))
            .any(|task| self.node_of(task).as_deref() == Some(node))
    }

    pub fn task_of(&self, job: &str, id: u64) -> Option<TaskInfo> {
        let task = self.tasks.get(&id).filter(|task| task.spec.job_id == job)?;
        let mut info = task_info(id, task);

        info.agent = self.node_of(task);

        Some(info)
    }

    pub fn task_detail(&self, id: u64) -> Option<TaskDetail> {
        let task = self.tasks.get(&id)?;
        let mut info = task_info(id, task);

        info.agent = self.node_of(task);

        Some(TaskDetail {
            task: info,
            events: task.events.clone(),
            nodes: self.lacking(task),
        })
    }

    fn lacking(&self, task: &Task) -> Vec<NodeLacks> {
        if !matches!(task.status, Status::Pending) {
            return Vec::new();
        }

        let loads = self.loads();

        let mut nodes: Vec<NodeLacks> = self
            .agents
            .iter()
            .map(|(id, agent)| {
                let mut lacks = agent.lacks(&task.spec, loads.get(id).copied().unwrap_or_default());

                if task.voted(&agent.key) {
                    lacks.push("a different key: it already returned a result of this task".into());
                }

                if lacks.is_empty() && yields(&self.agents, &loads, id, &task.spec, task.waited()) {
                    lacks.push("free resources on the machine: another node has more room".into());
                }

                NodeLacks {
                    node: agent.request.name.clone(),
                    lacks,
                }
            })
            .collect();

        nodes.sort_by(|a, b| a.node.cmp(&b.node));

        nodes
    }

    pub fn task_page(&self, job: &str, query: &TaskQuery) -> Option<TaskPage> {
        let stat = self.jobs.get(job)?;
        let limit = query.limit();
        let after = query.cursor.map_or(0, |cursor| cursor.saturating_add(1));

        let mut items: Vec<TaskInfo> = stat
            .tasks
            .range(after..)
            .filter(|id| self.tasks.get(id).is_some_and(|task| query.accepts(task.status.bucket())))
            .take(limit + 1)
            .filter_map(|id| self.task_of(job, *id))
            .collect();

        let more = items.len() > limit;

        items.truncate(limit);

        let next_cursor = items.last().filter(|_| more).map(|task| task.task_id);

        Some(TaskPage { items, next_cursor })
    }
}

fn task_info(id: u64, task: &Task) -> TaskInfo {
    let mut outputs: Vec<String> = task.outputs.keys().cloned().collect();
    outputs.sort();

    TaskInfo {
        task_id: id,
        status: task.status.label().into(),
        attempts: task.attempts,
        agent: task.agent.clone(),
        elapsed_ms: task.elapsed_ms,
        outcome: task.outcome.clone(),
        quarantined: task.quarantined,
        results: task.votes.len(),
        validated: matches!(task.status, Status::Done) && task.votes.len() >= QUORUM,
        retry_in_secs: task.waiting().map(|wait| wait.as_secs() + 1),
        log: !task.live.is_empty() || task.outputs.contains_key(LOG_NAME),
        outputs,
    }
}

pub struct Store {
    pub limits: Limits,
    journal: Journal,
    clusters: HashMap<String, Cluster>,
}

impl Store {
    pub fn new(limits: Limits, journal: Journal) -> Self {
        Self {
            limits,
            journal,
            clusters: HashMap::new(),
        }
    }

    pub fn open(&mut self, id: &str) -> &mut Cluster {
        self.clusters
            .entry(id.to_string())
            .or_insert_with(|| Cluster::new(id, &self.journal))
    }

    pub fn restore_cluster(&mut self, id: &str, next_task: u64) {
        let cluster = self.open(id);

        cluster.next_task = next_task;
        cluster.settles = Some(Instant::now() + SETTLE);
    }

    pub fn restore_module(&mut self, id: &str, sha: String, bytes: Bytes, used: SystemTime) {
        self.open(id).modules.insert(sha, Module { bytes, used });
    }

    pub fn restore_task(&mut self, id: &str, task_id: u64, saved: SavedTask) {
        let spec = match serde_json::from_str(&saved.spec) {
            Ok(spec) => spec,
            Err(error) => {
                eprintln!("database: task {task_id} was skipped: {error}");

                return;
            }
        };

        let mut task = Task::new(spec, saved.spec.len() as u64);

        task.status = match saved.status.as_str() {
            "staging" => Status::Staging,
            "pending" => Status::Pending,
            "running" => Status::Leased {
                agent: String::new(),
                attempt: u64::from(saved.attempts),
                expires: Instant::now(),
            },
            "done" => Status::Done,
            _ => Status::Failed,
        };

        task.attempts = saved.attempts;
        task.max_attempts = match (&task.spec.command, task.spec.retries) {
            (Some(_), None) => 1,
            _ => saved.max_attempts,
        };
        task.retry_at = saved.retry_at;
        task.quarantined = saved.quarantined;
        task.votes = serde_json::from_str(&saved.votes).unwrap_or_default();
        task.agent = saved.node;
        task.elapsed_ms = saved.elapsed_ms;
        task.outcome = saved.outcome;
        task.changed = saved.changed;
        task.started = saved.started;
        task.events = serde_json::from_str(&saved.events).unwrap_or_default();

        let cluster = self.open(id);

        cluster.jobs.add(&task.spec.job_id, task_id, millis(saved.changed));
        cluster.tasks.insert(task_id, task);
        cluster.count(task_id);
    }

    pub fn restore_job(&mut self, id: &str, job: &str, created: SystemTime) {
        if let Some(cluster) = self.get_mut(id) {
            cluster.jobs.created_at(job, millis(created));
        }
    }

    pub fn restore_trust(&mut self, id: &str, node: String, module: String, valid: u64, invalid: u64) {
        self.open(id).trust.insert((node, module), Trust { valid, invalid });
    }

    pub fn restore_file(&mut self, id: &str, task_id: u64, output: bool, name: String, bytes: Bytes) {
        if let Some(task) = self.open(id).tasks.get_mut(&task_id) {
            let files = if output { &mut task.outputs } else { &mut task.inputs };

            files.insert(name, bytes);
        }
    }

    /// Ends the leases of the previous run: their agents are unknown to this one.
    pub fn requeue_interrupted(&mut self) {
        for cluster in self.clusters.values_mut() {
            let mut interrupted = Vec::new();

            for (id, task) in &mut cluster.tasks {
                if !matches!(task.status, Status::Leased { .. }) {
                    continue;
                }

                if task.last_attempt() {
                    task.outcome = Some("the server restarted while the task was running, attempts exhausted".into());
                }

                task.log("lost", Some("the server restarted while the task was running"));
                task.fail(Duration::ZERO);

                interrupted.push(*id);
            }

            for id in interrupted {
                cluster.record_task(id);
            }

            cluster.recount();
        }

        self.advance_all();
    }

    fn advance_all(&mut self) {
        let open: Vec<String> = self
            .clusters
            .iter()
            .filter(|(_, cluster)| cluster.workflows.values().any(|workflow| !workflow.finished()))
            .map(|(id, _)| id.clone())
            .collect();

        for id in open {
            self.advance(&id);
        }
    }

    pub fn get(&self, cluster: &str) -> Option<&Cluster> {
        self.clusters.get(cluster)
    }

    pub fn get_mut(&mut self, cluster: &str) -> Option<&mut Cluster> {
        self.clusters.get_mut(cluster)
    }

    fn total(&self, count: impl Fn(&Cluster) -> usize) -> usize {
        self.clusters.values().map(count).sum()
    }

    pub fn make_room(&mut self, id: &str, extra: u64) -> Result<(), Denied> {
        loop {
            let used = self.get(id).map_or(0, |cluster| cluster.bytes);
            let total: u64 = self.clusters.values().map(|cluster| cluster.bytes).sum();

            let full = if used + extra > self.limits.cluster_bytes {
                "the storage of this cluster is full"
            } else if total + extra > self.limits.total_bytes {
                "the storage of this server is full, try again later"
            } else {
                return Ok(());
            };

            if !self.get_mut(id).is_some_and(|cluster| cluster.release(KEEP_FINISHED)) {
                return Err((StatusCode::INSUFFICIENT_STORAGE, full));
            }
        }
    }

    pub fn register(&mut self, id: &str, key: &str, request: RegisterRequest, drained: bool) -> Result<String, Denied> {
        if let Some(cluster) = self.get_mut(id) {
            let stale: Vec<String> = cluster
                .agents
                .iter()
                .filter(|(agent_id, agent)| {
                    agent.key == key
                        && agent.request.name == request.name
                        && agent.last_seen.elapsed().as_secs() >= REPLACE_SECS
                        && cluster.running(agent_id) == 0
                })
                .map(|(agent_id, _)| agent_id.clone())
                .collect();

            for agent_id in stale {
                cluster.agents.remove(&agent_id);
            }
        }

        if self.get(id).map_or(0, |cluster| cluster.agents.len()) >= self.limits.cluster_nodes {
            return Err((StatusCode::TOO_MANY_REQUESTS, "this cluster has reached its node limit"));
        }

        if self.total(|cluster| cluster.agents.len()) >= self.limits.total_nodes {
            return Err((StatusCode::TOO_MANY_REQUESTS, "this server has reached its node limit"));
        }

        let cluster = self.open(id);
        cluster.next_agent += 1;

        let agent_id = format!("a-{}", cluster.next_agent);

        cluster.agents.insert(
            agent_id.clone(),
            Agent {
                request,
                key: key.to_string(),
                last_seen: Instant::now(),
                completed: 0,
                meter: Meter::default(),
                drained,
                paused: false,
            },
        );

        Ok(agent_id)
    }

    pub fn put_module(&mut self, id: &str, sha: &str, bytes: Bytes) -> Result<(), Denied> {
        if self.get_mut(id).is_some_and(|cluster| cluster.use_module(sha)) {
            return Ok(());
        }

        self.make_room(id, file_size("", &bytes))?;

        let cluster = self.open(id);
        let used = SystemTime::now();

        cluster.journal.record(|| Change::Module {
            cluster: id.to_string(),
            sha: sha.to_string(),
            bytes: bytes.clone(),
            used,
        });

        cluster.modules.insert(
            sha.to_string(),
            Module {
                bytes,
                used,
            },
        );
        cluster.recount();

        Ok(())
    }

    pub fn create_task(&mut self, id: &str, spec: NewTask, spec_bytes: u64) -> Result<u64, Denied> {
        if spec.validate && spec.command.is_some() {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "only WebAssembly tasks can be validated"));
        }

        if spec.retries.is_some_and(|retries| retries > MAX_RETRIES) {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "a task can have at most 10 retries"));
        }

        if spec.command.is_none() && !self.get_mut(id).is_some_and(|cluster| cluster.use_module(&spec.module_sha)) {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "the module was not uploaded"));
        }

        if let Some(cluster) = self.get(id) {
            cluster.place(&spec)?;
        }

        self.make_place(id, &spec.job_id, 1)?;
        self.make_room(id, ITEM_BYTES + spec_size(&spec, spec_bytes))?;

        let task_id = self.insert_task(id, Task::new(spec, spec_bytes));
        let cluster = self.open(id);

        cluster.journal.record(|| Change::Together(cluster.new_task_change(task_id).into_iter().collect()));
        cluster.recount();

        Ok(task_id)
    }

    /// Queues tasks of one job that need no input: all of them, or none. The caller records them.
    pub fn queue_all(&mut self, id: &str, specs: Vec<NewTask>, bytes: u64) -> Result<Vec<u64>, Denied> {
        let Some(first) = specs.first() else {
            return Ok(Vec::new());
        };

        self.make_place(id, &first.job_id, specs.len())?;
        self.make_room(id, (ITEM_BYTES + spec_size(first, bytes)).saturating_mul(specs.len() as u64))?;

        let ids = specs
            .into_iter()
            .map(|spec| {
                let mut task = Task::new(spec, bytes);

                task.log("queued", None);
                task.set(Status::Pending);

                self.insert_task(id, task)
            })
            .collect();

        self.open(id).recount();

        Ok(ids)
    }

    fn insert_task(&mut self, id: &str, task: Task) -> u64 {
        let cluster = self.open(id);

        cluster.next_task += 1;

        let task_id = cluster.next_task;

        cluster.jobs.add(&task.spec.job_id, task_id, millis(task.changed));
        cluster.tasks.insert(task_id, task);
        cluster.count(task_id);

        task_id
    }

    /// Deletes old jobs until `count` more tasks of `job` stay within the limits.
    fn make_place(&mut self, id: &str, job: &str, count: usize) -> Result<(), Denied> {
        loop {
            let (jobs, tasks) = self.get(id).map_or((0, 0), |cluster| {
                let new = !cluster.jobs.contains(job);

                (cluster.jobs.len() + usize::from(new), cluster.tasks.len() + count)
            });

            let full = if jobs > self.limits.cluster_jobs {
                "this cluster has reached its job limit"
            } else if tasks > self.limits.cluster_tasks {
                "this cluster has reached its task limit"
            } else if self.total(|cluster| cluster.tasks.len()) + count > self.limits.total_tasks {
                "this server has reached its task limit, try again later"
            } else {
                return Ok(());
            };

            if !self.get_mut(id).is_some_and(|cluster| cluster.drop_finished_job(KEEP_FINISHED)) {
                return Err((StatusCode::TOO_MANY_REQUESTS, full));
            }
        }
    }

    pub fn reap(&mut self) {
        for cluster in self.clusters.values_mut() {
            cluster.reap(&self.limits);
        }

        self.advance_all();

        self.clusters.retain(|id, cluster| {
            if cluster.empty() {
                self.journal.record(|| Change::DropCluster { cluster: id.clone() });
            }

            !cluster.empty()
        });
    }
}

#[cfg(test)]
mod tests {
    use synapse_protocol::LimitsSpec;

    use super::*;

    const NODE: &str = "key";

    fn store() -> Store {
        let mut store = Store::new(Limits::default(), Journal::default());

        store.put_module("c", "sha", Bytes::from_static(b"module")).unwrap();

        store
    }

    fn join(store: &mut Store, key: &str) -> String {
        let request = RegisterRequest {
            name: key.into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            cpus: 1,
            memory_mb: 1024,
            shell: true,
            ..RegisterRequest::default()
        };

        store.register("c", key, request, false).unwrap()
    }

    fn queue(store: &mut Store, command: Option<&str>) -> u64 {
        let spec = NewTask {
            job_id: "job".into(),
            module_sha: "sha".into(),
            args: Vec::new(),
            input_names: vec!["in".into()],
            limits: LimitsSpec {
                memory_mb: 1,
                fuel: 1,
                timeout_secs: 1,
            },
            command: command.map(String::from),
            ..NewTask::default()
        };
        let id = store.create_task("c", spec, 0).unwrap();
        let task = task(store, id);

        task.inputs.insert("in".into(), Bytes::from_static(b"input"));
        task.set(Status::Pending);

        id
    }

    fn task(store: &mut Store, id: u64) -> &mut Task {
        store.get_mut("c").unwrap().tasks.get_mut(&id).unwrap()
    }

    fn claim(store: &mut Store, agent: &str) -> Option<Assignment> {
        store.get_mut("c").unwrap().claim(agent)
    }

    fn silence(store: &mut Store, id: u64, since: Duration) {
        let Status::Leased { expires, .. } = &mut task(store, id).status else {
            panic!("the task is not running");
        };

        *expires = Instant::now().checked_sub(since).unwrap();
        store.reap();
    }

    fn skip_wait(store: &mut Store, id: u64) {
        task(store, id).retry_at = None;
    }

    #[test]
    fn the_delay_doubles_and_stays_random_and_bounded() {
        let delay = Duration::from_secs(2);

        for (failures, full) in [(1, 2), (2, 4), (3, 8), (10, 60), (u32::MAX, 60)] {
            let full = Duration::from_secs(full);

            for _ in 0..50 {
                let wait = backoff(delay, failures);

                assert!(wait >= full / 2 && wait <= full, "{failures}: {wait:?}");
            }
        }

        assert_ne!(backoff(delay, 5), backoff(delay, 5));
        assert_eq!(backoff(Duration::ZERO, 3), Duration::ZERO);
    }

    #[test]
    fn many_short_texts_count_as_the_memory_they_take() {
        let mut store = store();
        let id = queue(&mut store, None);
        let mut spec = task(&mut store, id).spec.clone();

        spec.args = vec!["a".into(); 250_000];
        store.limits.cluster_bytes = 10 << 20;

        assert_eq!(store.create_task("c", spec, 1 << 20).unwrap_err().0, StatusCode::INSUFFICIENT_STORAGE);
    }

    #[test]
    fn a_silent_node_keeps_its_task_until_the_grace_window_ends() {
        let mut store = store();
        let node = join(&mut store, NODE);
        let other = join(&mut store, "other");
        let id = queue(&mut store, None);

        claim(&mut store, &node).unwrap();
        silence(&mut store, id, Duration::from_secs(20));

        assert!(matches!(task(&mut store, id).status, Status::Leased { .. }));
        assert!(claim(&mut store, &other).is_none());

        silence(&mut store, id, Duration::from_secs(31));

        assert!(matches!(task(&mut store, id).status, Status::Pending));
        assert!(task(&mut store, id).waiting().is_some());
        assert!(claim(&mut store, &other).is_none());

        skip_wait(&mut store, id);

        assert_eq!(claim(&mut store, &other).unwrap().attempt_id, 2);
    }

    #[test]
    fn a_task_that_loses_three_nodes_is_quarantined_until_released() {
        let mut store = store();
        let node = join(&mut store, NODE);
        let id = queue(&mut store, None);

        for _ in 0..=MODULE_RETRIES {
            skip_wait(&mut store, id);
            claim(&mut store, &node).unwrap();
            silence(&mut store, id, Duration::from_secs(31));
        }

        let info = store.get("c").unwrap().job_info("job");

        assert_eq!((info.failed, info.tasks[0].quarantined), (1, true));
        assert!(!task(&mut store, id).inputs.is_empty());
        assert!(!store.get_mut("c").unwrap().drop_unused_module(Duration::ZERO));
        assert!(claim(&mut store, &node).is_none());

        assert!(store.get_mut("c").unwrap().free(id));
        assert!(!store.get_mut("c").unwrap().free(id));

        assert_eq!(claim(&mut store, &node).unwrap().attempt_id, 4);

        task(&mut store, id).fail(Duration::from_secs(2));

        assert!(task(&mut store, id).waiting().unwrap() <= Duration::from_secs(2));
        assert!(matches!(task(&mut store, id).status, Status::Pending));
    }

    #[test]
    fn a_command_fails_at_once_and_is_not_quarantined() {
        let mut store = store();
        let node = join(&mut store, NODE);
        let id = queue(&mut store, Some("true"));

        claim(&mut store, &node).unwrap();
        silence(&mut store, id, Duration::from_secs(31));

        assert!(matches!(task(&mut store, id).status, Status::Failed));
        assert!(!store.get_mut("c").unwrap().free(id));
        assert!(task(&mut store, id).inputs.is_empty());
    }

    #[test]
    fn a_command_with_retries_moves_to_another_node_and_ends_in_quarantine() {
        let mut store = store();
        let node = join(&mut store, NODE);
        let other = join(&mut store, "other");
        let id = queue(&mut store, Some("true"));

        task(&mut store, id).spec.retries = Some(1);
        task(&mut store, id).max_attempts = 2;

        claim(&mut store, &node).unwrap();
        silence(&mut store, id, Duration::from_secs(31));

        assert!(matches!(task(&mut store, id).status, Status::Pending));

        skip_wait(&mut store, id);

        assert_eq!(claim(&mut store, &other).unwrap().attempt_id, 2);

        store.get_mut("c").unwrap().expel("other", Duration::ZERO);

        assert!(task(&mut store, id).quarantined);
        assert!(store.get_mut("c").unwrap().free(id));
        assert_eq!(task(&mut store, id).max_attempts, 4);
    }

    #[test]
    fn a_trusted_node_is_checked_less_often_as_its_record_grows() {
        let checks = |valid| (0..5000).filter(|_| !spared(valid)).count();

        assert_eq!(checks(TRUSTED - 1), 5000);
        assert!((350..650).contains(&checks(TRUSTED)));
        assert!((20..90).contains(&checks(100)));
    }

    #[test]
    fn a_dispute_without_a_third_node_ends_after_the_grace_window() {
        let mut store = store();
        let nodes = [join(&mut store, NODE), join(&mut store, "other")];
        let id = queue(&mut store, None);

        task(&mut store, id).spec.validate = true;

        for (agent, key) in nodes.iter().zip([NODE, "other"]) {
            claim(&mut store, agent).unwrap();
            task(&mut store, id).keep("out".into(), Bytes::new(), Some(key.into()));
            store.get_mut("c").unwrap().accept(id, key);
        }

        store.reap();

        assert!(matches!(task(&mut store, id).status, Status::Pending));

        task(&mut store, id).changed = SystemTime::now() - Duration::from_secs(61);
        join(&mut store, "third");
        store.reap();

        assert!(matches!(task(&mut store, id).status, Status::Pending));

        store.get_mut("c").unwrap().expel("third", Duration::ZERO);
        store.reap();

        assert!(task(&mut store, id).quarantined);
    }
}
