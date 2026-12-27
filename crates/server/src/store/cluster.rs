use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use synapse_protocol::{Assignment, NewTask, LEASE_SECS};
use tokio::sync::Notify;

use super::application::Application;
use super::task::{Status, Task};
use super::trust::{Trust, QUORUM};
use super::ITEM_BYTES;
use crate::history::{millis, Jobs};
use crate::journal::{Change, Journal};
use crate::limits::{refused, Denied, Refused};
use crate::live::Readers;
use crate::placement::{no_node, yields, Agent, Load, Rules, NO_CPU, NO_MEMORY, NO_PAIR};
use crate::workflow::Workflow;
use crate::{NO_AGENT, REPLACED};

pub(super) struct Module {
    pub(super) bytes: Bytes,
    pub(super) used: SystemTime,
    pub(super) files: OnceLock<Option<HashSet<String>>>,
}

#[derive(Default)]
pub struct Cluster {
    pub id: String,
    pub journal: Journal,
    pub(super) next_task: u64,
    pub(super) next_agent: u64,
    pub tasks: BTreeMap<u64, Task>,
    pub agents: HashMap<String, Agent>,
    pub(super) replaced: VecDeque<String>,
    pub(super) modules: HashMap<String, Module>,
    pub(super) trust: HashMap<(String, String), Trust>,
    pub(super) settles: Option<Instant>,
    pub bytes: u64,
    pub notify: Arc<Notify>,
    pub readers: Arc<Readers>,
    pub jobs: Jobs,
    pub workflows: HashMap<String, Workflow>,
    pub(super) applications: BTreeMap<String, Application>,
}

impl Cluster {
    pub(super) fn new(id: &str, journal: &Journal) -> Self {
        Self {
            id: id.to_string(),
            journal: journal.clone(),
            ..Self::default()
        }
    }

    pub(super) fn count(&mut self, id: u64) {
        let Some(task) = self.tasks.get_mut(&id) else {
            return;
        };

        let bucket = task.status.bucket();
        let before = task.counted.replace(bucket);

        self.jobs.moved(&task.spec.job_id, before, bucket, task.started.map(millis), millis(task.changed));

        let spent = std::mem::take(&mut task.spent_ms);

        if let Some(application) = task.spec.application.clone().filter(|_| spent > 0) {
            self.charge(&application, spent);
        }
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
            losses: task.losses,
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

    pub(super) fn use_module(&mut self, sha: &str) -> bool {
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
        self.tasks.values().filter(|task| matches!(&task.status, Status::Leased { agent, .. } if agent == agent_id)).count()
    }

    pub fn owns(&self, key: Option<&str>, agent_id: &str) -> bool {
        self.agents.get(agent_id).is_some_and(|agent| key == Some(agent.key.as_str()))
    }

    /// Why an agent id is not known.
    pub fn missing(&self, agent_id: &str) -> Denied {
        if self.replaced.iter().any(|replaced| replaced == agent_id) {
            REPLACED
        } else {
            NO_AGENT
        }
    }

    pub fn leased_to(&self, task: &Task, key: &str) -> bool {
        matches!(&task.status, Status::Leased { agent, .. } if self.owns(Some(key), agent))
    }

    pub fn module(&self, sha: &str, key: Option<&str>) -> Option<Bytes> {
        let allowed = key.is_none_or(|key| {
            self.tasks.values().any(|task| {
                let named = match &task.spec.command {
                    Some(_) => task.spec.project.as_deref() == Some(sha),
                    None => task.spec.module_sha == sha,
                };

                named && self.leased_to(task, key)
            })
        });

        self.modules.get(sha).filter(|_| allowed).map(|module| module.bytes.clone())
    }

    pub(super) fn loads(&self) -> HashMap<String, Load> {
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

        let loads = self.loads();
        let load = loads.get(agent_id).copied().unwrap_or_default();

        if agent.paused || !agent.open(load) {
            return None;
        }

        let name = agent.request.name.clone();

        let held = self.held();
        let waits = |spec: &NewTask| spec.application.as_ref().is_some_and(|name| held.contains_key(name));

        let (id, task) = self.tasks.iter_mut().find(|(_, task)| {
            task.claimable()
                && !waits(&task.spec)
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

    pub(super) fn settling(&self) -> bool {
        self.settles.is_some_and(|settles| Instant::now() < settles)
    }

    /// Refuses a task that no known node can run. A cluster without nodes accepts any task, and so does one
    /// restored a moment ago, because its nodes are still coming back.
    pub fn place(&self, spec: &NewTask) -> Result<(), Refused> {
        if spec.wait_for_node || self.settling() || self.agents.is_empty() {
            return Ok(());
        }

        let mut accepting = self.agents.values().filter(|agent| agent.accepts(spec)).peekable();

        if accepting.peek().is_none() {
            return Err(no_node(self.agents.values(), spec));
        }

        let empty = Load::default();
        let mut roomy = accepting.filter(|agent| agent.has_memory(spec, empty)).peekable();

        if roomy.peek().is_none() {
            return Err(refused(NO_MEMORY));
        }

        let able: HashSet<&str> = roomy.filter(|agent| agent.holds(spec, empty)).map(|agent| agent.key.as_str()).collect();

        if able.is_empty() {
            return Err(refused(NO_CPU));
        }

        if spec.validate && able.len() < QUORUM {
            return Err(refused(NO_PAIR));
        }

        Ok(())
    }

    pub fn rule(&mut self, key: &str, rules: &Rules) {
        for agent in self.agents.values_mut().filter(|agent| agent.key == key) {
            agent.rules = rules.clone();
        }

        self.notify.notify_waiters();
    }

    pub(super) fn empty(&self) -> bool {
        self.tasks.is_empty()
            && self.agents.is_empty()
            && self.modules.is_empty()
            && self.workflows.is_empty()
            && self.applications.is_empty()
    }
}
