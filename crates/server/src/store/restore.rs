use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;

use super::cluster::Module;
use super::task::{Status, Task};
use super::trust::Trust;
use super::{Store, SETTLE};
use crate::history::millis;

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

impl Store {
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
}
