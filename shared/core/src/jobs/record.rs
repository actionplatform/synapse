use std::borrow::Cow;

use bytes::Bytes;

use super::task::{Status, Task};
use crate::journal::{Change, Events};
use crate::state::{millis, Cluster, Holder};

impl Cluster {
    pub(crate) fn count(&mut self, id: u64) {
        let Some(task) = self.tasks.get_mut(&id) else {
            return;
        };

        let bucket = task.status.bucket();
        let before = task.counted.replace(bucket);

        let ended = self.jobs.moved(&task.spec.job_id, before, bucket, task.started.map(millis), millis(task.changed));

        let job = ended.then(|| task.spec.job_id.clone());
        let spent = std::mem::take(&mut task.spent_ms);

        if let Some(application) = task.spec.application.clone().filter(|_| spent > 0) {
            self.charge(&application, spent);
        }

        if let Some(job) = job {
            self.job_ended(&job);
        }
    }

    /// Call after every change of the state of a task: it keeps the totals of its job.
    pub fn record_task(&mut self, id: u64) {
        self.count(id);

        if self.tasks.contains_key(&id) {
            self.journal.record(|| Change::Together(self.task_change(id).into_iter().collect()));
        }

        if let Some(task) = self.tasks.get_mut(&id) {
            task.saved_events = task.next_event();
        }
    }

    /// The node of a running task, as JSON, so that a restarted server knows it.
    fn lease(&self, task: &Task) -> Option<String> {
        let Status::Leased { agent: id, .. } = &task.status else {
            return None;
        };

        let agent = self.agents.get(id)?;

        serde_json::to_string(&Holder {
            agent: id.into(),
            key: agent.key.as_str().into(),
            completed: agent.completed,
            request: Cow::Borrowed(&agent.request),
        })
        .ok()
    }

    pub fn task_change(&self, id: u64) -> Option<Change> {
        self.tasks.get(&id).map(|task| self.change_of(id, task, task.saved_events))
    }

    /// The change of a task with all its events, for a row that the database refused.
    pub(crate) fn whole_task_change(&self, id: u64) -> Option<Change> {
        self.tasks.get(&id).map(|task| self.change_of(id, task, 0))
    }

    fn change_of(&self, id: u64, task: &Task, saved: u64) -> Change {
        let from = saved.max(task.first_event);
        let new = task.events.iter().skip((from - task.first_event) as usize);
        let events = Events {
            first: task.first_event,
            from,
            new: new.filter_map(|event| serde_json::to_string(event).ok()).collect(),
        };

        Change::Task {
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
            events,
            lease: self.lease(task),
        }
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

    pub fn record_file(&self, task: u64, direction: &'static str, name: &str, bytes: &Bytes) {
        self.journal.record(|| Change::File {
            cluster: self.id.clone(),
            task,
            direction,
            name: name.to_string(),
            bytes: bytes.clone(),
        });
    }
}
