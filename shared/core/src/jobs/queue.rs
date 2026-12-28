use bytes::Bytes;
use http::StatusCode;
use synapse_protocol::identity::safe_name;
use synapse_protocol::{NewTask, MAX_RETRIES};

use super::task::{file_size, spec_size, Status, Task};
use super::{NO_INPUT, NO_TASK};
use crate::journal::Change;
use crate::limits::{refused, Denied, Refused, MAX_NAME};
use crate::state::{key, millis, same, sent, Cluster, Store, ITEM_BYTES, KEEP_FINISHED};

const BAD_JOB: Denied = (StatusCode::BAD_REQUEST, "bad job id");
const BAD_INPUT: Denied = (StatusCode::BAD_REQUEST, "bad input name");
const NOT_STAGING: Denied = (StatusCode::CONFLICT, "the task no longer takes inputs");
const NOT_DECLARED: Denied = (StatusCode::BAD_REQUEST, "the task does not declare this input");
const SENT: Denied = (StatusCode::CONFLICT, "the task was already sent");
const INCOMPLETE: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "an input is missing");

fn good_name(name: &str) -> bool {
    safe_name(name) && name.len() <= MAX_NAME && !name.contains('\0')
}

impl Cluster {
    /// An input of a task. An agent reads only those of the task it runs.
    pub fn input(&self, id: u64, name: &str, key: Option<&str>) -> Result<Bytes, Denied> {
        let task = self.tasks.get(&id).ok_or(NO_TASK)?;

        if key.is_some_and(|key| !self.leased_to(task, key)) {
            return Err(NO_TASK);
        }

        task.inputs.get(name).cloned().ok_or(NO_INPUT)
    }

    pub fn output(&self, id: u64, name: &str) -> Option<Bytes> {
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

        if self.task_keys.get(&sent) == Some(&id) {
            self.task_keys.remove(&sent);
        }
    }
}

impl Store {
    /// The task that an earlier request with the same key created.
    pub(crate) fn task_of_request(&self, id: &str, spec: &NewTask) -> Result<Option<u64>, Refused> {
        key(spec.request_key.as_deref())?;

        let kept = sent(&spec.application, &spec.request_key).zip(self.get(id)).and_then(|(sent, cluster)| {
            let task_id = *cluster.task_keys.get(&sent)?;

            Some((task_id, cluster.tasks.get(&task_id)?))
        });

        let Some((task_id, task)) = kept else {
            return Ok(None);
        };

        same(spec, &task.spec).map(|()| Some(task_id))
    }

    /// Creates a task, or finds the one that the same request created before. The flag tells which.
    pub fn create_task(&mut self, id: &str, spec: NewTask, spec_bytes: u64) -> Result<(u64, bool), Refused> {
        if let Some(task_id) = self.task_of_request(id, &spec)? {
            return Ok((task_id, true));
        }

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
            cluster.place(&spec)?;
        }

        self.make_place(id, &spec.job_id, 1).map_err(refused)?;
        self.make_room(id, ITEM_BYTES + spec_size(&spec, spec_bytes)).map_err(refused)?;

        let task_id = self.insert_task(id, Task::new(spec, spec_bytes));
        let cluster = self.open(id);

        cluster.journal.record(|| Change::Together(cluster.new_task_change(task_id).into_iter().collect()));
        cluster.recount();

        Ok((task_id, false))
    }

    /// Queues tasks of one job that need no input: all of them, or none. The caller records them.
    pub fn queue_all(&mut self, id: &str, specs: Vec<NewTask>, bytes: u64) -> Result<Vec<u64>, Denied> {
        let Some(first) = specs.first() else {
            return Ok(Vec::new());
        };

        self.make_place(id, &first.job_id, specs.len())?;
        self.make_room(id, (ITEM_BYTES + spec_size(first, bytes)).saturating_mul(specs.len() as u64))?;

        let ids = specs
            .into_iter()
            .map(|spec| {
                let mut task = Task::new(spec, bytes);

                task.log("queued", None);
                task.set(Status::Pending);

                self.insert_task(id, task)
            })
            .collect();

        self.open(id).recount();

        Ok(ids)
    }

    fn insert_task(&mut self, id: &str, task: Task) -> u64 {
        let cluster = self.open(id);

        cluster.next_task += 1;

        let task_id = cluster.next_task;

        cluster.add_task(task_id, task);

        task_id
    }

    /// Deletes old jobs until `count` more tasks of `job` stay within the limits.
    fn make_place(&mut self, id: &str, job: &str, count: usize) -> Result<(), Denied> {
        debug_assert_eq!(self.totals.tasks(), self.total(|cluster| cluster.tasks.len()));

        loop {
            let (jobs, tasks) = self.get(id).map_or((0, 0), |cluster| {
                let new = !cluster.jobs.contains(job);

                (cluster.jobs.len() + usize::from(new), cluster.tasks.len() + count)
            });

            let full = if jobs > self.limits.cluster_jobs {
                "this cluster has reached its job limit"
            } else if tasks > self.limits.cluster_tasks {
                "this cluster has reached its task limit"
            } else if self.totals.tasks() + count > self.limits.total_tasks {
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
        if spec.job_id.is_empty() || spec.job_id.len() > MAX_NAME || spec.job_id.contains('\0') {
            return Err(refused(BAD_JOB));
        }

        if !spec.input_names.iter().all(|name| good_name(name)) {
            return Err(refused(BAD_INPUT));
        }

        self.sign_task(id, sender, &mut spec)?;
        self.create_task(id, spec, sent)
    }

    pub fn put_input(&mut self, id: &str, task_id: u64, name: String, bytes: Bytes) -> Result<(), Denied> {
        let task = self.get(id).and_then(|cluster| cluster.tasks.get(&task_id)).ok_or(NO_TASK)?;

        if !matches!(task.status, Status::Staging) {
            return Err(NOT_STAGING);
        }

        if !task.spec.input_names.contains(&name) {
            return Err(NOT_DECLARED);
        }

        self.make_room(id, file_size(&name, &bytes))?;

        let cluster = self.get_mut(id).ok_or(NO_TASK)?;
        cluster.record_file(task_id, "in", &name, &bytes);

        let task = cluster.tasks.get_mut(&task_id).ok_or(NO_TASK)?;
        task.inputs.insert(name, bytes);
        cluster.recount();

        Ok(())
    }
}
