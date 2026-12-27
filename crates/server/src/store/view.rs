use synapse_protocol::{JobInfo, NodeLacks, TaskDetail, TaskInfo};

use super::cluster::Cluster;
use super::task::{Status, Task};
use super::trust::QUORUM;
use super::LOG_NAME;
use crate::history::{self, TaskPage, TaskQuery};
use crate::placement::yields;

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

        for (task_id, task) in self.tasks.iter().filter(|(_, task)| task.spec.job_id == id) {
            info.total += 1;

            let count = match task.status {
                Status::Staging => &mut info.staging,
                Status::Pending => &mut info.pending,
                Status::Leased { .. } => &mut info.running,
                Status::Done => &mut info.done,
                Status::Failed => &mut info.failed,
            };

            *count += 1;

            info.tasks.push(task_info(*task_id, task));
        }

        info
    }

    fn node_of(&self, task: &Task) -> Option<String> {
        match &task.status {
            Status::Leased { agent, .. } => self.agents.get(agent).map(|agent| agent.request.name.clone()),
            _ => task.agent.clone(),
        }
    }

    pub fn ran_on(&self, job: &history::JobStat, node: &str) -> bool {
        job.tasks.iter().filter_map(|id| self.tasks.get(id)).any(|task| self.node_of(task).as_deref() == Some(node))
    }

    pub fn task_of(&self, job: &str, id: u64) -> Option<TaskInfo> {
        let task = self.tasks.get(&id).filter(|task| task.spec.job_id == job)?;
        let mut info = task_info(id, task);

        info.agent = self.node_of(task);

        Some(info)
    }

    pub fn task_detail(&self, id: u64) -> Option<TaskDetail> {
        let task = self.tasks.get(&id)?;
        let mut info = task_info(id, task);

        info.agent = self.node_of(task);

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

    pub fn task_page(&self, job: &str, query: &TaskQuery) -> Option<TaskPage> {
        let stat = self.jobs.get(job)?;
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

        Some(TaskPage { items, next_cursor })
    }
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
        outcome: task.outcome.clone(),
        quarantined: task.quarantined,
        results: task.votes.len(),
        validated: matches!(task.status, Status::Done) && task.votes.len() >= QUORUM,
        retry_in_secs: task.waiting().map(|wait| wait.as_secs() + 1),
        log: !task.live.is_empty() || task.outputs.contains_key(LOG_NAME),
        outputs,
    }
}
