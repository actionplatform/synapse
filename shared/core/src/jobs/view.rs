use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use bytes::Bytes;
use synapse_protocol::{JobInfo, NodeLacks, TaskDetail, TaskInfo};
use tokio::sync::Notify;

use super::history::{JobDetail, JobPage, JobQuery, JobStat, JobSummary, TaskPage, TaskQuery};
use super::task::{Status, Task};
use super::{LOG_NAME, NO_JOB, NO_TASK};
use crate::artifacts::Content;
use crate::limits::Denied;
use crate::nodes::{yields, QUORUM};
use crate::state::{millis, Cluster};

const RECENT_JOBS: usize = 10;
const COMMAND_CHARS: usize = 200;
const SILENT: &str = "the node is silent and its lease ended: the task goes back to the queue unless the node answers";

impl Cluster {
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

        let ids = self.jobs.get(id).into_iter().flat_map(|stat| &stat.tasks);

        for (task_id, task) in ids.filter_map(|id| self.tasks.get_key_value(id)) {
            info.total += 1;

            let count = match task.status {
                Status::Staging => &mut info.staging,
                Status::Pending => &mut info.pending,
                Status::Leased { .. } => &mut info.running,
                Status::Done => &mut info.done,
                Status::Failed => &mut info.failed,
            };

            *count += 1;

            info.tasks.push(TaskInfo {
                agent: self.node_of(task).map(str::to_string),
                ..task_info(*task_id, task)
            });
        }

        info
    }

    /// Drops from a listing the tasks that are open, and those that ended before `since`.
    pub fn keep_ended_since(&self, info: &mut JobInfo, since: u64) {
        info.tasks.retain(|listed| {
            self.tasks.get(&listed.task_id).is_some_and(|task| task.finished() && millis(task.changed) >= since)
        });
    }

    fn node_of<'a>(&'a self, task: &'a Task) -> Option<&'a str> {
        match &task.status {
            Status::Leased { agent, .. } => self.agents.get(agent).map(|agent| agent.request.name.as_str()),
            _ => task.agent.as_deref(),
        }
    }

    pub fn ran_on(&self, job: &JobStat, node: &str) -> bool {
        if let Some(away) = &job.away {
            return away.nodes.iter().any(|name| name == node);
        }

        job.tasks.iter().filter_map(|id| self.tasks.get(id)).any(|task| self.node_of(task) == Some(node))
    }

    pub fn task_of(&self, job: &str, id: u64) -> Option<TaskInfo> {
        let task = self.tasks.get(&id).filter(|task| task.spec.job_id == job)?;
        let mut info = task_info(id, task);

        info.agent = self.node_of(task).map(str::to_string);

        Some(info)
    }

    pub fn task_detail(&self, id: u64) -> Option<TaskDetail> {
        let task = self.tasks.get(&id)?;
        let mut info = task_info(id, task);

        info.agent = self.node_of(task).map(str::to_string);

        Some(TaskDetail {
            task: info,
            events: task.events.clone(),
            nodes: self.lacking(task),
            held: self.reason_held(task),
        })
    }

    fn reason_held(&self, task: &Task) -> Option<String> {
        let name = task.spec.application.as_ref().filter(|_| matches!(task.status, Status::Pending))?;

        self.held().remove(name)
    }

    fn lacking(&self, task: &Task) -> Vec<NodeLacks> {
        if !matches!(task.status, Status::Pending) {
            return Vec::new();
        }

        let loads = self.loads();

        let mut nodes: Vec<NodeLacks> = self
            .agents
            .iter()
            .map(|(id, agent)| {
                let mut lacks = agent.lacks(&task.spec, loads.get(id).copied().unwrap_or_default());

                if task.voted(&agent.key) {
                    lacks.push("a different key: it already returned a result of this task".into());
                }

                if lacks.is_empty() && yields(&self.agents, &loads, id, &task.spec, task.waited()) {
                    lacks.push("free resources on the machine: another node has more room".into());
                }

                NodeLacks {
                    node: agent.request.name.clone(),
                    lacks,
                }
            })
            .collect();

        nodes.sort_by(|a, b| a.node.cmp(&b.node));

        nodes
    }

    pub fn task_page(&self, job: &str, query: &TaskQuery) -> Result<TaskPage, Denied> {
        let stat = self.jobs.get(job).ok_or(NO_JOB)?;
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

        Ok(TaskPage { items, next_cursor })
    }

    /// The ids of the last jobs, those of one application when it asks.
    pub fn recent(&self, sender: Option<&str>) -> Vec<String> {
        self.jobs.recent(sender).take(RECENT_JOBS).map(str::to_string).collect()
    }

    pub fn job_page(&self, query: &JobQuery) -> JobPage {
        let mut page = self.jobs.page(query, |job, node| self.ran_on(job, node));

        for summary in &mut page.items {
            self.describe(summary);
        }

        page
    }

    fn describe(&self, summary: &mut JobSummary) {
        let Some(job) = self.jobs.get(&summary.id) else {
            return;
        };

        if let Some(away) = &job.away {
            summary.request_key = away.request_key.clone();
            summary.command = away.command.clone();
            summary.nodes = away.nodes.clone();

            return;
        }

        let tasks = || job.tasks.iter().filter_map(|id| self.tasks.get(id));

        if let Some(first) = tasks().next() {
            summary.request_key = first.spec.request_key.clone();
            summary.command = first.spec.command.as_deref().and_then(first_line);
        }

        let nodes: BTreeSet<&str> = tasks().filter_map(|task| self.node_of(task)).collect();

        summary.nodes = nodes.into_iter().map(str::to_string).collect();
    }

    pub fn job_detail(&self, id: &str) -> Result<JobDetail, Denied> {
        let job = self.jobs.get(id).ok_or(NO_JOB)?;

        Ok(JobDetail {
            job: job.summary(id),
            now: millis(SystemTime::now()),
        })
    }

    pub fn log(&self, id: u64) -> Result<Bytes, Denied> {
        let task = self.tasks.get(&id).ok_or(NO_TASK)?;

        Ok(match task.outputs.get(LOG_NAME).and_then(Content::here) {
            Some(log) => log.clone(),
            None => Bytes::copy_from_slice(task.live.bytes()),
        })
    }

    /// What wakes the readers of the log of a task.
    pub fn log_wake(&self, job: &str, id: u64) -> Result<Arc<Notify>, Denied> {
        let task = self.tasks.get(&id).filter(|task| task.spec.job_id == job).ok_or(NO_TASK)?;

        Ok(task.wake.clone())
    }

    /// What is kept of the log of a task, the position of its first byte, and whether more may come.
    pub fn log_tail(&self, job: &str, id: u64) -> Result<(&[u8], u64, bool), Denied> {
        let task = self.tasks.get(&id).filter(|task| task.spec.job_id == job).ok_or(NO_TASK)?;
        let running = matches!(task.status, Status::Leased { .. });

        Ok(match task.outputs.get(LOG_NAME).and_then(Content::here) {
            Some(log) => (log, 0, running),
            None => (task.live.bytes(), task.live.start(), running),
        })
    }
}

pub(super) fn first_line(command: &str) -> Option<String> {
    let line = command.lines().map(str::trim).find(|line| !line.is_empty())?;

    Some(line.chars().take(COMMAND_CHARS).collect())
}

/// The outcome of the last attempt. While the next one runs it says so, and it tells when the node went silent.
fn outcome(task: &Task) -> Option<String> {
    let Status::Leased { expires, .. } = &task.status else {
        return task.outcome.clone();
    };

    if *expires < Instant::now() {
        return Some(SILENT.into());
    }

    task.outcome.as_ref().map(|outcome| format!("the attempt before ended: {outcome}"))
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
        outcome: outcome(task),
        quarantined: task.quarantined,
        results: task.votes.len(),
        validated: matches!(task.status, Status::Done) && task.votes.len() >= QUORUM,
        retry_in_secs: task.waiting().map(|wait| wait.as_secs() + 1),
        log: !task.live.is_empty() || task.outputs.contains_key(LOG_NAME),
        outputs,
    }
}
