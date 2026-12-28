use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use super::task::{budget, Status};
use super::{ENDED, NOT_SET_ASIDE, NO_JOB, NO_TASK};
use crate::journal::Change;
use crate::limits::Denied;
use crate::state::{idle, Cluster, Store};

impl Cluster {
    /// Ends the open tasks of a job. An agent that still runs one loses its lease.
    pub(crate) fn end_job(&mut self, job: &str) -> Vec<u64> {
        let ids: Vec<u64> = self.jobs.get(job).map_or_else(Vec::new, |stat| stat.tasks.iter().copied().collect());
        let mut cancelled = Vec::new();

        for id in ids {
            let Some(task) = self.tasks.get_mut(&id).filter(|task| !task.finished()) else {
                continue;
            };

            task.keep_attempt();
            task.outcome = Some("cancelled".into());
            task.retry_at = None;
            task.log("cancelled", None);
            task.set(Status::Failed);

            self.count(id);
            cancelled.push(id);
        }

        cancelled
    }

    pub(crate) fn drop_finished_job(&mut self, age: Duration) -> bool {
        let awaited = self.awaited_jobs();
        let mut jobs: HashMap<&str, (bool, SystemTime)> = HashMap::new();

        for task in self.tasks.values() {
            let entry = jobs.entry(&task.spec.job_id).or_insert((true, task.changed));

            entry.0 &= task.finished();
            entry.1 = entry.1.max(task.changed);
        }

        let oldest = jobs
            .into_iter()
            .filter(|(job, (finished, changed))| *finished && idle(*changed) >= age && !awaited.contains(*job))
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

    /// Queues a quarantined task again, with a new set of attempts.
    pub fn free(&mut self, id: u64) -> bool {
        let Some(task) = self.tasks.get_mut(&id).filter(|task| task.quarantined) else {
            return false;
        };

        task.quarantined = false;
        task.votes = Vec::new();
        task.losses = 0;
        task.max_attempts = task.attempts + budget(&task.spec);
        task.log("released", None);
        task.requeue(Duration::ZERO);

        self.record_task(id);
        self.recount();
        self.notify.notify_waiters();

        true
    }
}

impl Store {
    /// Stops the open tasks of a job.
    pub fn cancel_job(&mut self, id: &str, job: &str) -> Result<(), Denied> {
        let cluster = self.get_mut(id).filter(|cluster| cluster.jobs.contains(job)).ok_or(NO_JOB)?;
        let cancelled = cluster.end_job(job);

        if cancelled.is_empty() {
            return Err(ENDED);
        }

        cluster.journal.record(|| Change::Together(cancelled.iter().filter_map(|task| cluster.task_change(*task)).collect()));

        cluster.recount();
        self.advance(id);

        Ok(())
    }

    /// Takes a task out of quarantine.
    pub fn release_task(&mut self, id: &str, task: u64) -> Result<(), Denied> {
        let cluster = self.get_mut(id).ok_or(NO_TASK)?;

        if !cluster.tasks.contains_key(&task) {
            return Err(NO_TASK);
        }

        cluster.free(task).then_some(()).ok_or(NOT_SET_ASIDE)
    }
}
