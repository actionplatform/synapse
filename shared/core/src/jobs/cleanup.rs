use std::time::{Duration, UNIX_EPOCH};

use super::task::{budget, Status};
use super::{AWAITED, AWAY, ENDED, NOT_ENDED, NOT_SET_ASIDE, NO_JOB, NO_TASK};
use crate::journal::Change;
use crate::limits::Denied;
use crate::state::{idle, Cluster, Store};

impl Cluster {
    /// Ends the open tasks of a job. An agent that still runs one loses its lease.
    pub(crate) fn end_job(&mut self, job: &str) -> Vec<u64> {
        let ids: Vec<u64> = self.jobs.get(job).map_or_else(Vec::new, |stat| stat.tasks.iter().copied().collect());
        let mut cancelled = Vec::new();
        let mut losers = Vec::new();

        for id in ids {
            let Some(task) = self.tasks.get_mut(&id).filter(|task| !task.finished()) else {
                continue;
            };

            if let Status::Leased { agent, .. } = &task.status {
                losers.push(agent.clone());
            }

            task.keep_attempt();
            task.outcome = Some("cancelled".into());
            task.retry_at = None;
            task.log("cancelled", None);
            task.set(Status::Failed);

            self.count(id);
            cancelled.push(id);
        }

        for agent in losers {
            self.tell_lost(&agent);
        }

        cancelled
    }

    pub(crate) fn drop_finished_job(&mut self, age: Duration) -> bool {
        let old = |updated: u64| idle(UNIX_EPOCH + Duration::from_millis(updated)) >= age;
        let mut finished = self.jobs.finished().take_while(|(updated, _)| old(*updated)).peekable();

        if finished.peek().is_none() {
            return false;
        }

        let awaited = self.awaited_jobs();

        let Some(job_id) = finished.map(|(_, job)| job).find(|job| !awaited.contains(*job)).map(str::to_string) else {
            return false;
        };

        let (mut files, mut bytes) = (0, 0);

        let Some(stat) = self.jobs.remove(&job_id) else {
            return false;
        };

        if let Some(away) = stat.away {
            (files, bytes) = (away.files, away.file_bytes);

            for (id, key) in &away.keys {
                self.forget_key(key, *id);
            }
        }

        for id in stat.tasks {
            let held = self.tasks.get(&id).map(|task| task.files()).unwrap_or_default();

            files += held.0;
            bytes += held.1;
            self.drop_task(id);
        }

        self.recount();

        for change in Change::drop_job(&self.id, &job_id, files, bytes) {
            self.journal.record(|| change);
        }

        true
    }

    /// Deletes the files that the finished tasks of a job left.
    pub(crate) fn drop_files(&mut self, job: &str) {
        let ids: Vec<u64> = self.jobs.get(job).map_or_else(Vec::new, |stat| stat.tasks.iter().copied().collect());

        for task in ids {
            let Some(bytes) = self.tasks.get_mut(&task).filter(|task| task.finished()).and_then(|task| task.drop_outputs())
            else {
                continue;
            };

            self.journal.record(|| Change::DropOutputs {
                cluster: self.id.clone(),
                task,
                bytes,
            });
        }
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
        self.offer();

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

    /// Deletes the files that a finished job left, and answers how many bytes that gave back.
    pub fn free_job(&mut self, id: &str, job: &str) -> Result<u64, Denied> {
        let cluster = self.get(id).ok_or(NO_JOB)?;

        cluster.jobs.get(job).ok_or(NO_JOB)?.finished().ok_or(NOT_ENDED)?;

        if cluster.awaited_jobs().contains(job) {
            return Err(AWAITED);
        }

        if cluster.jobs.is_away(job) {
            return Err(AWAY);
        }

        Ok(self.freeing(id, |cluster| cluster.drop_files(job)))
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
