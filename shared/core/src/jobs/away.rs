use std::collections::{BTreeSet, HashSet};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use synapse_protocol::NewTask;

use super::history::{Jobs, DONE, FAILED};
use super::view::first_line;
use super::{Task, LOG_NAME, NOT_LEASED, NO_TASK};
use crate::artifacts::{Content, Place};
use crate::limits::Denied;
use crate::state::{millis, sent, Cluster, SavedTask, Sent, Store, Weighed, ITEM_BYTES};
use crate::workflows::{job, OPEN};

/// The events of a task that nobody counted, about as much as those of an attempt that ended.
const EVENTS_BYTES: u64 = 256;
/// How long tasks that came back stay at least, so the request that asked for them finds them.
const VISIT: Duration = Duration::from_secs(5);
/// The oldest change that may wait for the database while tasks leave the memory.
const UNSAVED: Duration = Duration::from_secs(60);

/// What memory keeps of a finished job whose tasks are only in the database.
pub struct Away {
    pub tasks: usize,
    pub newest: u64,
    pub files: u64,
    pub file_bytes: u64,
    /// What the tasks and their files count in the storage of the cluster.
    pub weight: u64,
    pub request_key: Option<String>,
    pub command: Option<String>,
    pub nodes: Vec<String>,
    pub(crate) keys: Vec<(u64, Sent)>,
}

/// The job whose tasks somebody asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    Job(String),
    /// The job of a task.
    Task(u64),
}

/// The tasks of a job as the database has them, with the sizes of their files.
#[derive(Clone, Default)]
pub struct SavedTasks {
    pub job: String,
    pub tasks: Vec<(u64, SavedTask)>,
    pub events: Vec<(u64, u64, String)>,
    pub files: Vec<(u64, bool, String, u64)>,
}

/// A finished job as the database sums it up.
pub struct SavedJob {
    pub tasks: u64,
    pub newest: u64,
    pub done: u64,
    pub started: Option<SystemTime>,
    pub changed: SystemTime,
    pub spec_bytes: u64,
    pub files: u64,
    pub file_bytes: u64,
    pub name_bytes: u64,
    /// The specification of the first task.
    pub first: String,
    pub nodes: Vec<String>,
    keys: Vec<(u64, Sent)>,
}

#[derive(Deserialize)]
struct Keyed {
    #[serde(default)]
    application: Option<String>,
    #[serde(default)]
    request_key: Option<String>,
}

impl SavedJob {
    pub fn new(tasks: u64, newest: u64, done: u64, changed: SystemTime) -> Self {
        Self {
            tasks,
            newest,
            done,
            started: None,
            changed,
            spec_bytes: 0,
            files: 0,
            file_bytes: 0,
            name_bytes: 0,
            first: String::new(),
            nodes: Vec::new(),
            keys: Vec::new(),
        }
    }

    /// Remembers the request that created a task.
    pub fn add_key(&mut self, task: u64, spec: &str) {
        let key = serde_json::from_str::<Keyed>(spec).ok().and_then(|spec| sent(&spec.application, &spec.request_key));

        self.keys.extend(key.map(|key| (task, key)));
    }
}

impl Cluster {
    /// The jobs of the stages of the workflows that go on.
    pub fn workflow_jobs(&self) -> HashSet<String> {
        self.workflows
            .of(OPEN)
            .flat_map(|(id, workflow)| workflow.spec.stages.iter().map(move |stage| job(id, &stage.name)))
            .collect()
    }

    /// The jobs of a workflow.
    pub fn stage_jobs(&self, name: &str) -> Vec<String> {
        let stages = self.workflows.get(name).into_iter().flat_map(|workflow| &workflow.spec.stages);

        stages.map(|stage| job(name, &stage.name)).collect()
    }

    pub(crate) fn task_count(&self) -> usize {
        self.tasks.len() + self.jobs.away_tasks()
    }

    /// Why a task is not here for the node that speaks of it.
    pub(crate) fn not_here(&self, id: u64) -> Denied {
        match self.jobs.away_tasks() > 0 && (1..=self.next_task).contains(&id) {
            true => NOT_LEASED,
            false => NO_TASK,
        }
    }

    /// Whether the tasks somebody asks for may be only in the database. Those in memory stay there for a while.
    pub fn away(&mut self, wanted: &Wanted) -> bool {
        let job = match wanted {
            Wanted::Job(job) => job,
            Wanted::Task(id) => match self.tasks.get(id) {
                Some(task) => &task.spec.job_id,
                None => return self.jobs.away_tasks() > 0 && (1..=self.next_task).contains(id),
            },
        };

        self.jobs.visit(job)
    }

    /// The task that a request with this key created.
    pub fn task_sent(&self, application: Option<&str>, key: Option<&str>) -> Option<u64> {
        let sent = sent(&application.map(str::to_string), &key.map(str::to_string))?;

        self.task_keys.get(&sent).copied()
    }

    /// Where the log of a task is when only the database holds it.
    pub fn absent_log(&self, id: u64) -> Option<Place> {
        let log = self.tasks.get(&id)?.outputs.get(LOG_NAME)?;

        log.here().is_none().then(|| Place::Task {
            cluster: self.id.clone(),
            task: id,
            output: true,
            name: LOG_NAME.into(),
        })
    }

    /// Takes the tasks of the finished jobs that nobody used for `rest` out of memory. The database has them.
    pub fn send_away(&mut self, rest: Duration) {
        if !self.journal.durable() || self.journal.backlog().age >= UNSAVED {
            return;
        }

        let resting = self.jobs.resting(rest, rest.max(VISIT));

        if resting.is_empty() {
            return;
        }

        let busy = self.workflow_jobs();

        for job in resting.into_iter().filter(|job| !busy.contains(job)) {
            if let Some(away) = self.summed(&job) {
                for id in self.jobs.leave(&job, away) {
                    self.tasks.remove(&id);
                }
            }
        }

        self.recount();
    }

    /// What stays in memory of a finished job, unless a task is in quarantine or has a log that only memory holds.
    fn summed(&self, job: &str) -> Option<Away> {
        let stat = self.jobs.get(job)?;
        let tasks: Vec<(u64, &Task)> = stat.tasks.iter().filter_map(|id| Some((*id, self.tasks.get(id)?))).collect();

        let stays = |task: &Task| {
            let unsaved_log = !task.live.is_empty() && !task.outputs.contains_key(LOG_NAME);

            !task.finished() || task.quarantined || unsaved_log
        };

        if tasks.iter().any(|(_, task)| stays(task)) {
            return None;
        }

        let first = tasks.first().map(|(_, task)| &task.spec)?;
        let nodes: BTreeSet<&str> = tasks.iter().filter_map(|(_, task)| task.agent.as_deref()).collect();
        let sizes = tasks.iter().map(|(_, task)| task.files());
        let (files, file_bytes) = sizes.fold((0, 0), |(files, bytes), held| (files + held.0, bytes + held.1));
        let key = |id: u64, task: &Task| Some((id, sent(&task.spec.application, &task.spec.request_key)?));

        Some(Away {
            tasks: tasks.len(),
            newest: tasks.last().map(|(id, _)| *id)?,
            files,
            file_bytes,
            weight: tasks.iter().map(|(_, task)| task.weight()).sum(),
            request_key: first.request_key.clone(),
            command: first.command.as_deref().and_then(first_line),
            nodes: nodes.into_iter().map(str::to_string).collect(),
            keys: tasks.iter().filter_map(|(id, task)| key(*id, task)).collect(),
        })
    }
}

impl Store {
    /// Puts back a finished job without its tasks.
    pub fn restore_finished(&mut self, id: &str, job: &str, saved: SavedJob) {
        let first: NewTask = serde_json::from_str(&saved.first).unwrap_or_else(|error| {
            tracing::warn!("database: the first task of a job was not read: {error}");

            NewTask::default()
        });

        let cluster = self.open(id);

        for (task, key) in &saved.keys {
            cluster.task_keys.entry(*key).or_insert(*task);
        }

        let mut counts = [0; 5];

        counts[DONE] = saved.done as usize;
        counts[FAILED] = saved.tasks.saturating_sub(saved.done) as usize;

        let away = Away {
            tasks: saved.tasks as usize,
            newest: saved.newest,
            files: saved.files,
            file_bytes: saved.file_bytes,
            weight: saved.tasks * (ITEM_BYTES + EVENTS_BYTES)
                + saved.spec_bytes
                + saved.files * ITEM_BYTES
                + saved.name_bytes
                + saved.file_bytes,
            request_key: first.request_key,
            command: first.command.as_deref().and_then(first_line),
            nodes: saved.nodes.into_iter().collect::<BTreeSet<_>>().into_iter().collect(),
            keys: saved.keys,
        };

        cluster.jobs.restore(job, first.application, counts, (saved.started.map(millis), millis(saved.changed)), away);
    }

    /// The finished jobs of the workflows that go on, whose tasks are only in the database.
    pub fn away_stages(&self) -> Vec<(String, String)> {
        self.cluster_ids()
            .into_iter()
            .flat_map(|id| {
                let jobs = self.get(&id).map(Cluster::workflow_jobs).unwrap_or_default();

                jobs.into_iter().map(move |job| (id.clone(), job))
            })
            .filter(|(id, job)| self.get(id).is_some_and(|cluster| cluster.jobs.is_away(job)))
            .collect()
    }

    /// Takes back the tasks of a job that left the memory. Does nothing for a job that is here or gone.
    pub fn recall(&mut self, id: &str, saved: SavedTasks) {
        let Some(created) = self.get_mut(id).and_then(|cluster| cluster.jobs.come_back(&saved.job)) else {
            return;
        };

        for (task, row) in saved.tasks {
            self.restore_task(id, task, row);
        }

        for (task, number, event) in saved.events {
            self.restore_event(id, task, number, &event);
        }

        for (task, output, name, size) in saved.files {
            self.restore_file(id, task, output, name, Content::Saved(size));
        }

        if let Some(cluster) = self.get_mut(id) {
            cluster.jobs.created_at(&saved.job, created);
            cluster.jobs.visit(&saved.job);
            cluster.recount();
        }
    }
}

impl Jobs {
    /// The finished jobs that ended `rest` ago or more and whose tasks nobody asked for in the last `visit`.
    fn resting(&self, rest: Duration, visit: Duration) -> Vec<String> {
        let last = millis(SystemTime::now()).saturating_sub(rest.as_millis() as u64);

        let rests = |job: &str| {
            self.get(job).is_some_and(|stat| !stat.unsaved && stat.visited.is_none_or(|visited| visited.elapsed() >= visit))
        };

        self.here()
            .take_while(|(updated, _)| *updated <= last)
            .map(|(_, job)| job)
            .filter(|job| rests(job))
            .map(str::to_string)
            .collect()
    }
}
