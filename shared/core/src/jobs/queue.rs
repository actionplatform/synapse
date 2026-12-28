use bytes::Bytes;
use http::StatusCode;
use sha2::{Digest, Sha256};
use synapse_protocol::identity::safe_name;
use synapse_protocol::{NewJob, NewTask, MAX_RETRIES};

use super::task::{file_size, spec_size, Status, Task};
use super::{AWAY, NO_INPUT, NO_TASK};
use crate::artifacts::Content;
use crate::journal::Change;
use crate::limits::{refused, Denied, Refused, MAX_NAME};
use crate::state::{key, millis, same, sent, Cluster, Sent, Store, ITEM_BYTES, KEEP_FINISHED, OTHER};

const BAD_JOB: Denied = (StatusCode::BAD_REQUEST, "bad job id");
const BAD_INPUT: Denied = (StatusCode::BAD_REQUEST, "bad input name");
const NOT_STAGING: Denied = (StatusCode::CONFLICT, "the task no longer takes inputs");
const NOT_DECLARED: Denied = (StatusCode::BAD_REQUEST, "the task does not declare this input");
const SENT: Denied = (StatusCode::CONFLICT, "the task was already sent");
const NO_TASKS: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "the request has no tasks");
const TOO_MANY: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "a request creates at most 10000 tasks");
const OTHER_JOB: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "the tasks of one request belong to one job");
const MAX_TOGETHER: usize = 10_000;
const INCOMPLETE: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "an input is missing");

fn good_name(name: &str) -> bool {
    safe_name(name) && name.len() <= MAX_NAME && !name.contains('\0')
}

/// Checks the names in a task.
fn named(spec: &NewTask) -> Result<(), Refused> {
    if spec.job_id.is_empty() || spec.job_id.len() > MAX_NAME || spec.job_id.contains('\0') {
        return Err(refused(BAD_JOB));
    }

    if !spec.input_names.iter().all(|name| good_name(name)) {
        return Err(refused(BAD_INPUT));
    }

    Ok(())
}

/// The key of one task of a request that has many.
fn key_of(key: &str, index: usize) -> String {
    hex::encode(Sha256::digest(format!("synapse job v1\n{index}\n{key}")))
}

/// Tasks of one job whose names were checked, which takes no lock.
pub struct ReadyJob {
    tasks: Vec<NewTask>,
    /// The size of each task as text.
    sizes: Vec<u64>,
    /// The key that one more task of the same request would have.
    next_key: Option<String>,
}

impl ReadyJob {
    pub fn first(&self) -> Option<&NewTask> {
        self.tasks.first()
    }

    pub fn new(job: NewJob) -> Result<Self, Refused> {
        let NewJob {
            request_key,
            mut tasks,
        } = job;
        let job_id = tasks.first().ok_or_else(|| refused(NO_TASKS))?.job_id.clone();

        key(request_key.as_deref())?;

        if tasks.len() > MAX_TOGETHER {
            return Err(refused(TOO_MANY));
        }

        if tasks.iter().any(|task| task.job_id != job_id) {
            return Err(refused(OTHER_JOB));
        }

        for (index, task) in tasks.iter_mut().enumerate() {
            named(task)?;

            task.request_key = request_key.as_deref().map(|key| key_of(key, index));
        }

        Ok(Self {
            sizes: tasks.iter().map(|task| serde_json::to_vec(task).map_or(0, |text| text.len() as u64)).collect(),
            next_key: request_key.map(|key| key_of(&key, tasks.len())),
            tasks,
        })
    }
}

impl Cluster {
    /// An input of a task. An agent reads only those of the task it runs.
    pub fn input(&self, id: u64, name: &str, key: Option<&str>) -> Result<Content, Denied> {
        let task = self.tasks.get(&id).ok_or(NO_TASK)?;

        if key.is_some_and(|key| !self.leased_to(task, key)) {
            return Err(NO_TASK);
        }

        task.inputs.get(name).cloned().ok_or(NO_INPUT)
    }

    pub fn output(&self, id: u64, name: &str) -> Option<Content> {
        self.tasks.get(&id)?.outputs.get(name).cloned()
    }

    /// Queues a task whose inputs all arrived.
    pub fn send_task(&mut self, id: u64) -> Result<(), Denied> {
        let task = self.tasks.get_mut(&id).ok_or(NO_TASK)?;

        if !matches!(task.status, Status::Staging) {
            return Err(SENT);
        }

        if !task.spec.input_names.iter().all(|name| task.inputs.contains_key(name)) {
            return Err(INCOMPLETE);
        }

        task.log("queued", None);
        task.set(Status::Pending);
        self.record_task(id);
        self.offer();

        Ok(())
    }

    pub(crate) fn add_task(&mut self, id: u64, task: Task) {
        if let Some(sent) = sent(&task.spec.application, &task.spec.request_key) {
            self.task_keys.entry(sent).or_insert(id);
        }

        self.jobs.add(&task.spec.job_id, id, millis(task.changed), task.spec.application.as_deref());
        self.tasks.insert(id, task);
        self.count(id);
    }

    pub(crate) fn drop_task(&mut self, id: u64) {
        let Some(sent) = self.tasks.remove(&id).and_then(|task| sent(&task.spec.application, &task.spec.request_key)) else {
            return;
        };

        self.forget_key(&sent, id);
    }

    pub(super) fn forget_key(&mut self, sent: &Sent, id: u64) {
        if self.task_keys.get(sent) == Some(&id) {
            self.task_keys.remove(sent);
        }
    }
}

impl Store {
    /// The task that an earlier request with the same key created.
    pub(crate) fn task_of_request(&self, id: &str, spec: &NewTask) -> Result<Option<u64>, Refused> {
        key(spec.request_key.as_deref())?;

        let kept = sent(&spec.application, &spec.request_key).zip(self.get(id)).and_then(|(sent, cluster)| {
            let task_id = *cluster.task_keys.get(&sent)?;

            Some((task_id, cluster.tasks.get(&task_id)))
        });

        let Some((task_id, task)) = kept else {
            return Ok(None);
        };

        same(spec, &task.ok_or_else(|| refused(AWAY))?.spec).map(|()| Some(task_id))
    }

    /// The tasks that an earlier request with the same key created.
    fn tasks_of_request(&self, id: &str, job: &ReadyJob) -> Result<Option<Vec<u64>>, Refused> {
        let kept = job.tasks.iter().map(|task| self.task_of_request(id, task)).collect::<Result<Vec<_>, _>>()?;

        if kept.iter().all(Option::is_none) {
            return Ok(None);
        }

        let longer = sent(&job.tasks[0].application, &job.next_key)
            .zip(self.get(id))
            .is_some_and(|(sent, cluster)| cluster.task_keys.contains_key(&sent));

        match kept.into_iter().collect::<Option<Vec<u64>>>() {
            Some(ids) if !longer => Ok(Some(ids)),
            _ => Err(refused(OTHER)),
        }
    }

    /// Refuses a task that cannot run here.
    fn check_task(&mut self, id: &str, spec: &NewTask) -> Result<(), Refused> {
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
            cluster.place(spec)?;
        }

        Ok(())
    }

    /// Creates a task, or finds the one that the same request created before. The flag tells which.
    pub fn create_task(&mut self, id: &str, spec: NewTask, spec_bytes: u64) -> Result<(u64, bool), Refused> {
        if let Some(task_id) = self.task_of_request(id, &spec)? {
            return Ok((task_id, true));
        }

        self.check_task(id, &spec)?;
        self.make_space(id, &spec.job_id, 1, ITEM_BYTES + spec_size(&spec, spec_bytes)).map_err(refused)?;

        let task_id = self.insert_task(id, Task::new(spec, spec_bytes));
        let cluster = self.open(id);

        cluster.journal.record(|| Change::Together(cluster.new_task_change(task_id).into_iter().collect()));
        cluster.settle();

        Ok((task_id, false))
    }

    /// Queues tasks of one job that need no input: all of them, or none. The caller records them.
    pub fn queue_all(&mut self, id: &str, specs: Vec<NewTask>, bytes: u64) -> Result<Vec<u64>, Denied> {
        let Some(first) = specs.first() else {
            return Ok(Vec::new());
        };

        let size = (ITEM_BYTES + spec_size(first, bytes)).saturating_mul(specs.len() as u64);

        self.make_space(id, &first.job_id, specs.len(), size)?;

        let ids = specs
            .into_iter()
            .map(|spec| {
                let mut task = Task::new(spec, bytes);

                task.log("queued", None);
                task.set(Status::Pending);

                self.insert_task(id, task)
            })
            .collect();

        self.open(id).settle();

        Ok(ids)
    }

    fn insert_task(&mut self, id: &str, task: Task) -> u64 {
        let cluster = self.open(id);

        cluster.next_task += 1;

        let task_id = cluster.next_task;

        cluster.add_task(task_id, task);

        task_id
    }

    /// Reserves places for `count` more tasks of `job` and the bytes they take, or nothing.
    fn make_space(&mut self, id: &str, job: &str, count: usize, bytes: u64) -> Result<(), Denied> {
        self.make_place(id, job, count)?;

        let made = self.make_room(id, bytes);

        if made.is_err() {
            self.open(id).settle();
        }

        made
    }

    /// Deletes old jobs until `count` more tasks of `job` stay within the limits, and reserves their places.
    fn make_place(&mut self, id: &str, job: &str, count: usize) -> Result<(), Denied> {
        if self.get(id).is_some_and(|cluster| cluster.jobs.is_away(job)) {
            return Err(AWAY);
        }

        loop {
            let (jobs, tasks) = self.get(id).map_or((0, 0), |cluster| {
                let new = !cluster.jobs.contains(job);

                (cluster.jobs.len() + usize::from(new), cluster.task_count() + count)
            });

            let full = if jobs > self.limits.cluster_jobs {
                "this cluster has reached its job limit"
            } else if tasks > self.limits.cluster_tasks {
                "this cluster has reached its task limit"
            } else if !self.reserve_tasks(id, count) {
                "this server has reached its task limit, try again later"
            } else {
                return Ok(());
            };

            if !self.get_mut(id).is_some_and(|cluster| cluster.drop_finished_job(KEEP_FINISHED)) {
                return Err((StatusCode::TOO_MANY_REQUESTS, full));
            }
        }
    }

    /// Checks a task, names who sends it and creates it.
    pub fn submit_task(&mut self, id: &str, sender: Option<&str>, mut spec: NewTask, sent: u64) -> Result<(u64, bool), Refused> {
        named(&spec)?;
        self.sign_tasks(id, sender, std::slice::from_mut(&mut spec))?;
        self.create_task(id, spec, sent)
    }

    /// Creates all the tasks of a request or none, or finds those that the same request created before. The flag tells which.
    /// The tasks that take no input are queued.
    pub fn submit_job(&mut self, id: &str, sender: Option<&str>, mut job: ReadyJob) -> Result<(Vec<u64>, bool), Refused> {
        self.sign_tasks(id, sender, &mut job.tasks)?;

        if let Some(ids) = self.tasks_of_request(id, &job)? {
            return Ok((ids, true));
        }

        for (index, task) in job.tasks.iter().enumerate() {
            self.check_task(id, task).map_err(|(status, reason)| (status, format!("task {}: {reason}", index + 1)))?;
        }

        let sizes = job.tasks.iter().zip(&job.sizes);
        let bytes: u64 = sizes.map(|(task, size)| ITEM_BYTES + spec_size(task, *size)).sum();

        self.make_space(id, &job.tasks[0].job_id, job.tasks.len(), bytes).map_err(refused)?;

        let ids: Vec<u64> = job
            .tasks
            .into_iter()
            .zip(job.sizes)
            .map(|(spec, size)| {
                let mut task = Task::new(spec, size);

                if task.spec.input_names.is_empty() {
                    task.log("queued", None);
                    task.set(Status::Pending);
                }

                self.insert_task(id, task)
            })
            .collect();

        let cluster = self.open(id);

        cluster.journal.record(|| Change::Together(ids.iter().filter_map(|task| cluster.new_task_change(*task)).collect()));
        cluster.settle();
        cluster.offer();

        Ok((ids, false))
    }

    pub fn put_input(&mut self, id: &str, task_id: u64, name: String, bytes: Bytes) -> Result<(), Denied> {
        let task = self.get(id).and_then(|cluster| cluster.tasks.get(&task_id)).ok_or(NO_TASK)?;

        if !matches!(task.status, Status::Staging) {
            return Err(NOT_STAGING);
        }

        if !task.spec.input_names.contains(&name) {
            return Err(NOT_DECLARED);
        }

        self.make_room(id, file_size(&name, bytes.len() as u64))?;

        let cluster = self.get_mut(id).ok_or(NO_TASK)?;
        cluster.record_file(task_id, "in", &name, &bytes);

        let task = cluster.tasks.get_mut(&task_id).ok_or(NO_TASK)?;
        task.inputs.insert(name, bytes.into());
        cluster.settle();

        Ok(())
    }
}
