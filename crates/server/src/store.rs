use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::StatusCode;
use synapse_protocol::{Assignment, JobInfo, NewTask, RegisterRequest, TaskInfo, LEASE_SECS};
use tokio::sync::Notify;

use crate::limits::{Denied, Limits};

pub const MAX_ATTEMPTS: u32 = 3;

const ITEM_BYTES: u64 = 1024;
const REPLACE_SECS: u64 = 3;
const FORGET_AGENT: Duration = Duration::from_secs(600);
const KEEP_FINISHED: Duration = Duration::from_secs(600);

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

pub struct Task {
    pub spec: NewTask,
    pub inputs: HashMap<String, Bytes>,
    pub outputs: HashMap<String, Bytes>,
    pub status: Status,
    pub attempts: u32,
    pub agent: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub outcome: Option<String>,
    spec_bytes: u64,
    changed: Instant,
}

impl Task {
    fn new(spec: NewTask, spec_bytes: u64) -> Self {
        Self {
            spec,
            inputs: HashMap::new(),
            outputs: HashMap::new(),
            status: Status::Staging,
            attempts: 0,
            agent: None,
            elapsed_ms: None,
            outcome: None,
            spec_bytes,
            changed: Instant::now(),
        }
    }

    pub fn finished(&self) -> bool {
        matches!(self.status, Status::Done | Status::Failed)
    }

    pub fn set(&mut self, status: Status) {
        self.status = status;
        self.changed = Instant::now();

        if self.finished() {
            self.inputs = HashMap::new();
        }
    }

    pub fn retry(&mut self) {
        self.outputs = HashMap::new();
        self.set(Status::Pending);
    }

    pub fn last_attempt(&self) -> bool {
        self.attempts >= MAX_ATTEMPTS || self.spec.command.is_some()
    }

    fn size(&self) -> u64 {
        let files: u64 = self
            .inputs
            .iter()
            .chain(&self.outputs)
            .map(|(name, bytes)| file_size(name, bytes))
            .sum();

        ITEM_BYTES + self.spec_bytes + files + self.outcome.as_ref().map_or(0, |outcome| outcome.len() as u64)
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

struct Module {
    bytes: Bytes,
    used: Instant,
}

#[derive(Default)]
pub struct Cluster {
    next_task: u64,
    next_agent: u64,
    pub tasks: BTreeMap<u64, Task>,
    pub agents: HashMap<String, Agent>,
    modules: HashMap<String, Module>,
    pub bytes: u64,
    pub notify: Arc<Notify>,
}

impl Cluster {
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
        let agent = self.agents.get_mut(agent_id)?;
        agent.last_seen = Instant::now();

        let shell = agent.request.shell;
        let labels = agent.request.labels.clone();
        let total = agent.request.memory_mb;

        let reserved = self
            .tasks
            .values()
            .filter(|task| task.spec.command.is_some())
            .filter(|task| matches!(&task.status, Status::Leased { agent, .. } if agent == agent_id))
            .fold(0u64, |sum, task| sum.saturating_add(task.spec.limits.memory_mb));

        let (id, task) = self.tasks.iter_mut().find(|(_, task)| {
            let spec = &task.spec;

            matches!(task.status, Status::Pending)
                && (shell || spec.command.is_none())
                && spec.runs_on.iter().all(|label| labels.contains(label))
                && (spec.command.is_none() || reserved.saturating_add(spec.limits.memory_mb) <= total)
        })?;

        task.attempts += 1;

        let attempt = task.attempts as u64;

        task.set(Status::Leased {
            agent: agent_id.to_string(),
            attempt,
            expires: Instant::now() + Duration::from_secs(LEASE_SECS),
        });

        let spec = task.spec.clone();

        Some(Assignment {
            task_id: *id,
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

    fn jobs(&self) -> HashSet<&str> {
        self.tasks.values().map(|task| task.spec.job_id.as_str()).collect()
    }

    fn drop_finished_job(&mut self, idle: Duration) -> bool {
        let mut jobs: HashMap<&str, (bool, Instant)> = HashMap::new();

        for task in self.tasks.values() {
            let entry = jobs.entry(&task.spec.job_id).or_insert((true, task.changed));

            entry.0 &= task.finished();
            entry.1 = entry.1.max(task.changed);
        }

        let oldest = jobs
            .into_iter()
            .filter(|(_, (finished, changed))| *finished && changed.elapsed() >= idle)
            .min_by_key(|(_, (_, changed))| *changed)
            .map(|(job_id, _)| job_id.to_string());

        let Some(job_id) = oldest else {
            return false;
        };

        self.tasks.retain(|_, task| task.spec.job_id != job_id);
        self.recount();

        true
    }

    fn drop_unused_module(&mut self, idle: Duration) -> bool {
        let used: HashSet<&str> = self
            .tasks
            .values()
            .filter(|task| !task.finished())
            .map(|task| task.spec.module_sha.as_str())
            .collect();

        let oldest = self
            .modules
            .iter()
            .filter(|(sha, module)| !used.contains(sha.as_str()) && module.used.elapsed() >= idle)
            .min_by_key(|(_, module)| module.used)
            .map(|(sha, _)| sha.clone());

        let Some(sha) = oldest else {
            return false;
        };

        self.modules.remove(&sha);
        self.recount();

        true
    }

    fn release(&mut self, idle: Duration) -> bool {
        self.drop_finished_job(idle) || self.drop_unused_module(idle)
    }

    fn reap(&mut self, retention: Duration) {
        let now = Instant::now();
        let mut requeued = false;

        for task in self.tasks.values_mut() {
            match task.status {
                Status::Leased { expires, .. } if expires < now => {
                    if task.last_attempt() {
                        task.outcome = Some("lease expired, attempts exhausted".into());
                        task.set(Status::Failed);
                    } else {
                        task.retry();
                        requeued = true;
                    }
                }
                Status::Staging | Status::Pending if task.changed.elapsed() >= retention => {
                    task.outcome = Some("expired before an agent took it".into());
                    task.set(Status::Failed);
                }
                _ => {}
            }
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

        while self.release(retention) {}

        self.recount();

        if requeued {
            self.notify.notify_waiters();
        }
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

            let (label, count) = match task.status {
                Status::Staging => ("staging", &mut info.staging),
                Status::Pending => ("pending", &mut info.pending),
                Status::Leased { .. } => ("running", &mut info.running),
                Status::Done => ("done", &mut info.done),
                Status::Failed => ("failed", &mut info.failed),
            };

            *count += 1;

            let mut outputs: Vec<String> = task.outputs.keys().cloned().collect();
            outputs.sort();

            info.tasks.push(TaskInfo {
                task_id: *task_id,
                status: label.into(),
                attempts: task.attempts,
                agent: task.agent.clone(),
                elapsed_ms: task.elapsed_ms,
                outcome: task.outcome.clone(),
                outputs,
            });
        }

        info
    }
}

pub struct Store {
    pub limits: Limits,
    clusters: HashMap<String, Cluster>,
}

impl Store {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            clusters: HashMap::new(),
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

        let cluster = self.clusters.entry(id.to_string()).or_default();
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
        if let Some(module) = self.get_mut(id).and_then(|cluster| cluster.modules.get_mut(sha)) {
            module.used = Instant::now();

            return Ok(());
        }

        self.make_room(id, file_size("", &bytes))?;

        let cluster = self.clusters.entry(id.to_string()).or_default();

        cluster.modules.insert(
            sha.to_string(),
            Module {
                bytes,
                used: Instant::now(),
            },
        );
        cluster.recount();

        Ok(())
    }

    pub fn create_task(&mut self, id: &str, spec: NewTask, spec_bytes: u64) -> Result<u64, Denied> {
        if spec.command.is_none() {
            let module = self.get_mut(id).and_then(|cluster| cluster.modules.get_mut(&spec.module_sha));

            let Some(module) = module else {
                return Err((StatusCode::UNPROCESSABLE_ENTITY, "the module was not uploaded"));
            };

            module.used = Instant::now();
        }

        loop {
            let (jobs, tasks) = self.get(id).map_or((0, 0), |cluster| {
                let jobs = cluster.jobs();
                let new = !jobs.contains(spec.job_id.as_str());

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

        let cluster = self.clusters.entry(id.to_string()).or_default();
        cluster.next_task += 1;

        let task_id = cluster.next_task;

        cluster.tasks.insert(task_id, Task::new(spec, spec_bytes));
        cluster.recount();

        Ok(task_id)
    }

    pub fn reap(&mut self) {
        let retention = self.limits.retention;

        for cluster in self.clusters.values_mut() {
            cluster.reap(retention);
        }

        self.clusters.retain(|_, cluster| !cluster.empty());
    }
}
