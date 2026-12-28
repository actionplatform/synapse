use std::borrow::Cow;
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use synapse_protocol::{NewTask, RegisterRequest};

use super::{millis, Cluster, Store};
use crate::artifacts::{digest, Content, Module, Place};
use crate::jobs::{Status, Task, LOG_NAME, RUNNING};
use crate::nodes::{Agent, Rules, Trust};
use crate::workflows::{OPEN, SHARD};

/// How long the nodes of a restored cluster have to come back.
const SETTLE: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct SavedTask {
    pub spec: String,
    pub status: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub losses: u32,
    pub retry_at: Option<SystemTime>,
    pub quarantined: bool,
    pub votes: String,
    pub node: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub outcome: Option<String>,
    pub changed: SystemTime,
    pub started: Option<SystemTime>,
    pub events: String,
    pub lease: Option<String>,
}

/// The node that runs a task, as the state keeps it.
#[derive(Serialize, Deserialize)]
pub(crate) struct Holder<'a> {
    pub agent: Cow<'a, str>,
    pub key: Cow<'a, str>,
    pub completed: u64,
    pub request: Cow<'a, RegisterRequest>,
}

impl Cluster {
    fn absent(&self) -> Vec<Place> {
        let awaited = self.awaited_jobs();
        let mut absent = Vec::new();

        for (id, task) in self.tasks.iter() {
            let read = awaited.contains(&task.spec.job_id);

            for (name, content) in &task.outputs {
                let used = read || name == LOG_NAME || (!task.finished() && self.compares(*id, name));

                if content.here().is_none() && used {
                    absent.push(Place::Task {
                        cluster: self.id.clone(),
                        task: *id,
                        output: true,
                        name: name.clone(),
                    });
                }
            }
        }

        for sha in self.needed_projects() {
            if self.modules.get(sha).is_some_and(|module| module.content.here().is_none()) {
                absent.push(Place::Module {
                    cluster: self.id.clone(),
                    sha: sha.to_string(),
                });
            }
        }

        absent
    }

    /// Puts back the node of a running task under the id that it knows.
    fn restore_agent(&mut self, holder: Holder) -> String {
        let id = holder.agent.into_owned();
        let number = id.strip_prefix("a-").and_then(|number| number.parse().ok()).unwrap_or_default();

        self.next_agent = self.next_agent.max(number);

        let agent = self
            .agents
            .entry(id.clone())
            .or_insert_with(|| Agent::new(holder.key.into_owned(), holder.request.into_owned(), Rules::default()));

        agent.completed = agent.completed.max(holder.completed);

        id
    }
}

impl Store {
    pub fn restore_cluster(&mut self, id: &str, next_task: u64) {
        let cluster = self.open(id);

        cluster.next_task = next_task;
        cluster.settles = Some(Instant::now() + SETTLE);
    }

    pub fn restore_module(&mut self, id: &str, sha: String, content: Content, used: SystemTime) {
        self.open(id).modules.insert(sha, Module::new(content, used));
    }

    pub fn restore_task(&mut self, id: &str, task_id: u64, saved: SavedTask) {
        let mut spec: NewTask = match serde_json::from_str(&saved.spec) {
            Ok(spec) => spec,
            Err(error) => {
                tracing::warn!("database: task {task_id} was skipped: {error}");

                return;
            }
        };

        let sibling = self
            .get(id)
            .and_then(|cluster| cluster.tasks.get(cluster.jobs.get(&spec.job_id)?.tasks.last()?))
            .map(|task| &task.spec.env);

        spec.env = std::mem::take(&mut spec.env).shared_with(SHARD, sibling);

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
            (Some(_), None) => 1 + saved.losses,
            _ => saved.max_attempts,
        };
        task.losses = saved.losses;
        task.retry_at = saved.retry_at;
        task.quarantined = saved.quarantined;
        task.votes = serde_json::from_str(&saved.votes).unwrap_or_default();
        task.agent = saved.node;
        task.elapsed_ms = saved.elapsed_ms;
        task.outcome = saved.outcome;
        task.changed = saved.changed;
        task.started = saved.started;
        task.events = serde_json::from_str(&saved.events).unwrap_or_default();
        task.saved_events = task.next_event();

        let cluster = self.open(id);

        if let Some(lease) = saved.lease.filter(|_| matches!(task.status, Status::Leased { .. })) {
            match serde_json::from_str(&lease) {
                Ok(holder) => task.resume(cluster.restore_agent(holder)),
                Err(error) => tracing::warn!("database: the node of task {task_id} was skipped: {error}"),
            }
        }

        cluster.add_task(task_id, task);
    }

    pub fn restore_event(&mut self, id: &str, task_id: u64, number: u64, event: &str) {
        let Some(task) = self.get_mut(id).and_then(|cluster| cluster.tasks.get_mut(&task_id)) else {
            return;
        };

        match serde_json::from_str(event) {
            Ok(event) => task.restore_event(number, event),
            Err(error) => tracing::warn!("database: an event of task {task_id} was skipped: {error}"),
        }
    }

    pub fn restore_job(&mut self, id: &str, job: &str, created: SystemTime) {
        if let Some(cluster) = self.get_mut(id) {
            cluster.jobs.created_at(job, millis(created));
        }
    }

    pub fn restore_trust(&mut self, id: &str, node: String, module: String, valid: u64, invalid: u64) {
        self.open(id).trust.entry(node).or_default().insert(module, Trust { valid, invalid });
    }

    pub fn restore_file(&mut self, id: &str, task_id: u64, output: bool, name: String, content: Content) {
        let cluster = self.open(id);
        let compared = output && cluster.compares(task_id, &name);

        let Some(task) = cluster.tasks.get_mut(&task_id) else {
            return;
        };

        if output {
            let digest = content.here().filter(|_| compared && !task.finished()).map(|bytes| digest(bytes));

            task.keep(name, content, digest);
        } else {
            task.inputs.insert(name, content);
        }
    }

    /// The files that open work reads or compares while the state is locked, and that only the database holds.
    pub fn absent(&self) -> Vec<Place> {
        self.clusters.values().flat_map(Cluster::absent).collect()
    }

    /// Takes the bytes of a file that was restored without them.
    pub fn fill(&mut self, place: Place, bytes: Bytes) {
        match place {
            Place::Task {
                cluster,
                task,
                output,
                name,
            } => self.restore_file(&cluster, task, output, name, bytes.into()),
            Place::Module { cluster, sha } => {
                if let Some(cluster) = self.get_mut(&cluster) {
                    cluster.warm(&sha, &bytes);
                }
            }
        }
    }

    /// Goes on with the attempts of the previous run whose nodes may come back, and queues the others again. `rules` gives
    /// what the owner decided about a node, or nothing for one that is not admitted.
    pub fn resume(&mut self, rules: impl Fn(&str, &str) -> Option<Rules>) {
        for (cluster_id, cluster) in &mut self.clusters {
            cluster.agents.retain(|_, agent| match rules(cluster_id, &agent.key) {
                Some(rules) => {
                    agent.rules = rules;

                    true
                }
                None => false,
            });

            let held = |task: &Task| matches!(&task.status, Status::Leased { agent, .. } if cluster.agents.contains_key(agent));
            let interrupted: Vec<u64> = cluster.tasks.of(RUNNING).filter(|(_, task)| !held(task)).map(|(id, _)| *id).collect();

            for id in interrupted {
                if let Some(task) = cluster.tasks.get_mut(&id) {
                    task.lose("the server restarted while the task was running", Duration::ZERO);
                }

                cluster.record_task(id);
            }

            cluster.recount();
            cluster.moving = cluster.workflows.of(OPEN).map(|(name, _)| name.clone()).collect();
        }

        for id in self.cluster_ids() {
            self.advance(&id);
        }
    }
}
