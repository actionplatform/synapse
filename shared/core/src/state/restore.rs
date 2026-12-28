use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;

use super::{millis, Store};
use crate::artifacts::Module;
use crate::jobs::{Status, Task, RUNNING};
use crate::nodes::Trust;
use crate::workflows::OPEN;

/// How long the nodes of a restored cluster have to come back.
const SETTLE: Duration = Duration::from_secs(60);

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
}

impl Store {
    pub fn restore_cluster(&mut self, id: &str, next_task: u64) {
        let cluster = self.open(id);

        cluster.next_task = next_task;
        cluster.settles = Some(Instant::now() + SETTLE);
    }

    pub fn restore_module(&mut self, id: &str, sha: String, bytes: Bytes, used: SystemTime) {
        self.open(id).modules.insert(sha, Module::new(bytes, used));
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

        let cluster = self.open(id);

        cluster.add_task(task_id, task);
    }

    pub fn restore_job(&mut self, id: &str, job: &str, created: SystemTime) {
        if let Some(cluster) = self.get_mut(id) {
            cluster.jobs.created_at(job, millis(created));
        }
    }

    pub fn restore_trust(&mut self, id: &str, node: String, module: String, valid: u64, invalid: u64) {
        self.open(id).trust.entry(node).or_default().insert(module, Trust { valid, invalid });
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
            let interrupted: Vec<u64> = cluster.tasks.of(RUNNING).map(|(id, _)| *id).collect();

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
