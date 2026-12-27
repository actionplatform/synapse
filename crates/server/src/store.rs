mod application;
mod cleanup;
mod cluster;
mod files;
mod handover;
mod request;
mod restore;
mod task;
#[cfg(test)]
mod tests;
mod trust;
mod view;

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use axum::http::StatusCode;
use synapse_protocol::{NewTask, RegisterRequest, MAX_RETRIES};

use crate::history::millis;
use crate::journal::{Change, Journal};
use crate::limits::{refused, Denied, Limits, Refused};
use crate::placement::{Agent, Rules};
use crate::usage::Meter;
use cluster::Module;
use task::spec_size;

pub use application::Application;
pub use cluster::Cluster;
pub use restore::SavedTask;
pub use task::{file_size, Status, Task};

pub const LOG_NAME: &str = "output.log";

const ITEM_BYTES: u64 = 1024;
const FORGET_AGENT: Duration = Duration::from_secs(600);
/// A paused phone sleeps, and reports about every 15 minutes.
pub const FORGET_PAUSED: Duration = Duration::from_secs(3600);
pub const KEEP_FINISHED: Duration = Duration::from_secs(600);
const SETTLE: Duration = Duration::from_secs(60);

pub fn idle(since: SystemTime) -> Duration {
    since.elapsed().unwrap_or_default()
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
        self.clusters.entry(id.to_string()).or_insert_with(|| Cluster::new(id, &self.journal))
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

    /// Adds a node, in the place of the one its key or its device already has. Answers its rules.
    pub fn register(
        &mut self,
        id: &str,
        key: &str,
        request: RegisterRequest,
        mut rules: Rules,
    ) -> Result<(String, Rules), Denied> {
        let delay = self.limits.retry_delay;
        let old = self.get_mut(id).map_or_else(Vec::new, |cluster| cluster.replace(key, request.device.as_deref(), delay));
        let completed = old.iter().map(|agent| agent.completed).sum();

        rules.drained |= old.iter().any(|agent| agent.rules.drained);

        if let Some(agent) = old.iter().find(|agent| rules.limits.is_empty() && !agent.rules.limits.is_empty()) {
            rules.limits = agent.rules.limits.clone();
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
                completed,
                meter: Meter::default(),
                rules: rules.clone(),
                paused: false,
            },
        );

        Ok((agent_id, rules))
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

        cluster.modules.insert(sha.to_string(), Module::new(bytes, used));
        cluster.recount();

        Ok(())
    }

    /// Creates a task, or finds the one that the same request created before. The flag tells which.
    pub fn create_task(&mut self, id: &str, spec: NewTask, spec_bytes: u64) -> Result<(u64, bool), Refused> {
        if let Some(task_id) = self.task_of_request(id, &spec)? {
            return Ok((task_id, true));
        }

        if spec.validate && spec.command.is_some() {
            return Err(refused((StatusCode::UNPROCESSABLE_ENTITY, "only WebAssembly tasks can be validated")));
        }

        if spec.retries.is_some_and(|retries| retries > MAX_RETRIES) {
            return Err(refused((StatusCode::UNPROCESSABLE_ENTITY, "a task can have at most 10 retries")));
        }

        if spec.command.is_none() && !self.get_mut(id).is_some_and(|cluster| cluster.use_module(&spec.module_sha)) {
            return Err(refused((StatusCode::UNPROCESSABLE_ENTITY, "the module was not uploaded")));
        }

        if let Some(reason) = synapse_protocol::tools::unknown(&spec.requires) {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, reason));
        }

        spec.check_files().map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;

        if let Some(project) = &spec.project {
            self.require_project(id, project).map_err(refused)?;
        }

        if let Some(cluster) = self.get(id) {
            cluster.place(&spec)?;
        }

        self.make_place(id, &spec.job_id, 1).map_err(refused)?;
        self.make_room(id, ITEM_BYTES + spec_size(&spec, spec_bytes)).map_err(refused)?;

        let task_id = self.insert_task(id, Task::new(spec, spec_bytes));
        let cluster = self.open(id);

        cluster.journal.record(|| Change::Together(cluster.new_task_change(task_id).into_iter().collect()));
        cluster.recount();

        Ok((task_id, false))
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

        cluster.jobs.add(&task.spec.job_id, task_id, millis(task.changed), task.spec.application.as_deref());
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

        self.clusters.retain(|_, cluster| !cluster.empty());
    }
}
