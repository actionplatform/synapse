use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use axum::http::StatusCode;
use rand_core::{OsRng, RngCore};
use synapse_protocol::{Assignment, JobInfo, NewTask, RegisterRequest, TaskInfo, LEASE_SECS};
use tokio::sync::Notify;

use crate::history::{self, millis, Jobs, TaskPage, TaskQuery};
use crate::journal::{Change, Journal};
use crate::limits::{Denied, Limits};
use crate::live::LiveLog;

pub const MAX_ATTEMPTS: u32 = 3;
pub const LOG_NAME: &str = "output.log";

const MAX_DELAY: Duration = Duration::from_secs(60);
const ITEM_BYTES: u64 = 1024;
const REPLACE_SECS: u64 = 3;
const FORGET_AGENT: Duration = Duration::from_secs(600);
const KEEP_FINISHED: Duration = Duration::from_secs(600);
const SETTLE: Duration = Duration::from_secs(60);

const NO_NODE: Denied = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "no node of this cluster accepts this task: check its labels and --allow-shell",
);
const NO_MEMORY: Denied = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "no node of this cluster has the memory this task asks for",
);

fn idle(since: SystemTime) -> Duration {
    since.elapsed().unwrap_or_default()
}

/// A number from 0 to 1 that nobody can predict.
fn chance() -> f64 {
    f64::from(OsRng.next_u32()) / f64::from(u32::MAX)
}

/// Doubles the delay on each failure, then takes a random part of its second half.
fn backoff(delay: Duration, failures: u32) -> Duration {
    let full = delay.saturating_mul(1 << failures.saturating_sub(1).min(16)).min(MAX_DELAY);

    full.mul_f64(0.5 + chance() / 2.0)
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

pub struct SavedTask {
    pub spec: String,
    pub status: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub retry_at: Option<SystemTime>,
    pub quarantined: bool,
    pub node: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub outcome: Option<String>,
    pub changed: SystemTime,
    pub started: Option<SystemTime>,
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
    spec_bytes: u64,
    changed: SystemTime,
    started: Option<SystemTime>,
    counted: Option<usize>,
}

impl Task {
    fn new(spec: NewTask, spec_bytes: u64) -> Self {
        Self {
            max_attempts: if spec.command.is_some() { 1 } else { MAX_ATTEMPTS },
            retry_at: None,
            quarantined: false,
            spec,
            inputs: HashMap::new(),
            outputs: HashMap::new(),
            live: LiveLog::default(),
            status: Status::Staging,
            attempts: 0,
            agent: None,
            elapsed_ms: None,
            outcome: None,
            spec_bytes,
            changed: SystemTime::now(),
            started: None,
            counted: None,
        }
    }

    pub fn finished(&self) -> bool {
        matches!(self.status, Status::Done | Status::Failed)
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
            self.quarantined = self.spec.command.is_none();
            self.set(Status::Failed);

            return;
        }

        let failures = (self.attempts + MAX_ATTEMPTS).saturating_sub(self.max_attempts);

        self.requeue(backoff(delay, failures));
    }

    fn waiting(&self) -> Option<Duration> {
        self.retry_at?.duration_since(SystemTime::now()).ok()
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

        ITEM_BYTES + self.spec_bytes + files + self.live.len() as u64 + self.outcome.as_ref().map_or(0, |outcome| outcome.len() as u64)
    }
}

pub fn file_size(name: &str, bytes: &Bytes) -> u64 {
    ITEM_BYTES + name.len() as u64 + bytes.len() as u64
}

pub struct Agent {
    pub request: RegisterRequest,
    pub last_seen: Instant,
    pub completed: u64,
    pub key: String,
}

impl Agent {
    fn accepts(&self, spec: &NewTask) -> bool {
        (self.request.shell || spec.command.is_none())
            && spec.runs_on.iter().all(|label| self.request.labels.contains(label))
    }

    fn holds(&self, spec: &NewTask, reserved: u64) -> bool {
        reserved.saturating_add(spec.limits.memory_mb) <= self.request.memory_mb
    }
}

struct Module {
    bytes: Bytes,
    used: SystemTime,
}

#[derive(Default)]
pub struct Cluster {
    id: String,
    journal: Journal,
    next_task: u64,
    next_agent: u64,
    pub tasks: BTreeMap<u64, Task>,
    pub agents: HashMap<String, Agent>,
    modules: HashMap<String, Module>,
    settles: Option<Instant>,
    pub bytes: u64,
    pub notify: Arc<Notify>,
    pub jobs: Jobs,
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

        let Some(task) = self.tasks.get(&id) else {
            return;
        };

        self.journal.record(|| Change::Task {
            cluster: self.id.clone(),
            id,
            status: task.status.label(),
            attempts: task.attempts,
            max_attempts: task.max_attempts,
            retry_at: task.retry_at,
            quarantined: task.quarantined,
            node: task.agent.clone(),
            elapsed_ms: task.elapsed_ms,
            outcome: task.outcome.clone(),
            changed: task.changed,
            started: task.started,
        });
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

        self.bytes = modules + self.tasks.values().map(Task::size).sum::<u64>();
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

    pub fn claim(&mut self, agent_id: &str) -> Option<Assignment> {
        self.agents.get_mut(agent_id)?.last_seen = Instant::now();

        let agent = &self.agents[agent_id];

        let reserved = self
            .tasks
            .values()
            .filter(|task| matches!(&task.status, Status::Leased { agent, .. } if agent == agent_id))
            .fold(0u64, |sum, task| sum.saturating_add(task.spec.limits.memory_mb));

        let (id, task) = self.tasks.iter_mut().find(|(_, task)| {
            task.claimable() && agent.accepts(&task.spec) && agent.holds(&task.spec, reserved)
        })?;

        task.attempts += 1;
        task.retry_at = None;
        task.started.get_or_insert_with(SystemTime::now);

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
            env: spec.env,
        })
    }

    /// Refuses a task that no known node can run. A cluster without nodes accepts any task, and so does one
    /// restored a moment ago, because its nodes are still coming back.
    fn place(&self, spec: &NewTask) -> Result<(), Denied> {
        let settling = self.settles.is_some_and(|settles| Instant::now() < settles);

        if spec.wait_for_node || settling || self.agents.is_empty() {
            return Ok(());
        }

        let mut accepting = self.agents.values().filter(|agent| agent.accepts(spec)).peekable();

        if accepting.peek().is_none() {
            return Err(NO_NODE);
        }

        if !accepting.any(|agent| agent.holds(spec, 0)) {
            return Err(NO_MEMORY);
        }

        Ok(())
    }

    /// Forgets the agents of a revoked key and fails the tasks they hold.
    pub fn expel(&mut self, key: &str) {
        let gone: Vec<String> = self
            .agents
            .iter()
            .filter(|(_, agent)| agent.key == key)
            .map(|(id, _)| id.clone())
            .collect();

        let mut failed = Vec::new();

        for (id, task) in &mut self.tasks {
            if matches!(&task.status, Status::Leased { agent, .. } if gone.contains(agent)) {
                task.outcome = Some("node revoked".into());
                task.set(Status::Failed);
                failed.push(*id);
            }
        }

        for id in failed {
            self.record_task(id);
        }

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
        self.recount();

        self.journal.record(|| Change::DropModule {
            cluster: self.id.clone(),
            sha,
        });

        true
    }

    fn release(&mut self, age: Duration) -> bool {
        self.drop_finished_job(age) || self.drop_unused_module(age)
    }

    /// Queues a quarantined task again, with a new set of attempts.
    pub fn free(&mut self, id: u64) -> bool {
        let Some(task) = self.tasks.get_mut(&id).filter(|task| task.quarantined) else {
            return false;
        };

        task.quarantined = false;
        task.max_attempts = task.attempts + MAX_ATTEMPTS;
        task.requeue(Duration::ZERO);

        self.record_task(id);
        self.recount();
        self.notify.notify_waiters();

        true
    }

    fn reap(&mut self, limits: &Limits) {
        let now = Instant::now();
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
                    task.fail(limits.retry_delay);
                    changed.push(*id);
                }
                Status::Staging | Status::Pending if idle(task.changed) >= limits.retention => {
                    task.outcome = Some("expired before an agent took it".into());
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
            .filter(|(id, agent)| agent.last_seen.elapsed() >= FORGET_AGENT && self.running(id) == 0)
            .map(|(id, _)| id.clone())
            .collect();

        for id in gone {
            self.agents.remove(&id);
        }

        while self.release(limits.retention) {}

        self.recount();
    }

    fn empty(&self) -> bool {
        self.tasks.is_empty() && self.agents.is_empty() && self.modules.is_empty()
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

    fn open(&mut self, id: &str) -> &mut Cluster {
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
        task.max_attempts = if task.spec.command.is_some() { 1 } else { saved.max_attempts };
        task.retry_at = saved.retry_at;
        task.quarantined = saved.quarantined;
        task.agent = saved.node;
        task.elapsed_ms = saved.elapsed_ms;
        task.outcome = saved.outcome;
        task.changed = saved.changed;
        task.started = saved.started;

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

                task.fail(Duration::ZERO);

                interrupted.push(*id);
            }

            for id in interrupted {
                cluster.record_task(id);
            }

            cluster.recount();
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

    pub fn register(&mut self, id: &str, key: &str, request: RegisterRequest) -> Result<String, Denied> {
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
        if spec.command.is_none() && !self.get_mut(id).is_some_and(|cluster| cluster.use_module(&spec.module_sha)) {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "the module was not uploaded"));
        }

        if let Some(cluster) = self.get(id) {
            cluster.place(&spec)?;
        }

        loop {
            let (jobs, tasks) = self.get(id).map_or((0, 0), |cluster| {
                let jobs = &cluster.jobs;
                let new = !jobs.contains(&spec.job_id);

                (jobs.len() + usize::from(new), cluster.tasks.len() + 1)
            });

            let full = if jobs > self.limits.cluster_jobs {
                "this cluster has reached its job limit"
            } else if tasks > self.limits.cluster_tasks {
                "this cluster has reached its task limit"
            } else if self.total(|cluster| cluster.tasks.len()) >= self.limits.total_tasks {
                "this server has reached its task limit, try again later"
            } else {
                break;
            };

            if !self.get_mut(id).is_some_and(|cluster| cluster.drop_finished_job(KEEP_FINISHED)) {
                return Err((StatusCode::TOO_MANY_REQUESTS, full));
            }
        }

        self.make_room(id, ITEM_BYTES + spec_bytes)?;

        let cluster = self.open(id);
        cluster.next_task += 1;

        let task_id = cluster.next_task;
        let task = Task::new(spec, spec_bytes);

        cluster.journal.record(|| Change::NewTask {
            cluster: id.to_string(),
            id: task_id,
            job: task.spec.job_id.clone(),
            spec: serde_json::to_string(&task.spec).unwrap_or_default(),
            changed: task.changed,
        });

        cluster.jobs.add(&task.spec.job_id, task_id, millis(task.changed));
        cluster.tasks.insert(task_id, task);
        cluster.count(task_id);
        cluster.recount();

        Ok(task_id)
    }

    pub fn reap(&mut self) {
        for cluster in self.clusters.values_mut() {
            cluster.reap(&self.limits);
        }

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
            labels: Vec::new(),
        };

        store.register("c", key, request).unwrap()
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
            runs_on: Vec::new(),
            image: None,
            env: Default::default(),
            wait_for_node: false,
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

        for _ in 0..MAX_ATTEMPTS {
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
}
