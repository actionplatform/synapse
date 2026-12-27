use std::time::SystemTime;

use axum::body::Bytes;
use axum::extract::{Extension, Path, State as Shared};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use synapse_protocol::workflow::{NewStage, NewWorkflow, NewWorkflowResponse, When, WorkflowInfo, WorkflowSummary};

use crate::auth::Caller;
use crate::history::{millis, FAILED};
use crate::journal::Change;
use crate::limits::{refused, Denied, Refused};
use crate::store::{idle, Cluster, Store, KEEP_FINISHED, LOG_NAME};
use crate::workflow::{check, job, task, Decision, Report, State, Workflow};
use crate::App;

const RECENT: usize = 50;

const NO_WORKFLOW: Denied = (StatusCode::NOT_FOUND, "no such workflow");
const ENDED: Denied = (StatusCode::CONFLICT, "the workflow already ended");
const TOO_MANY: Denied = (StatusCode::TOO_MANY_REQUESTS, "this cluster has reached its workflow limit");

impl Cluster {
    /// How a started stage ended, or nothing while its tasks go on.
    fn ended(&self, id: &str, stage: &NewStage, workflow: &mut Workflow) -> Option<(State, Option<String>)> {
        let Some(stat) = self.jobs.get(&job(id, &stage.name)) else {
            return Some((State::Failed, Some("the server no longer holds its job".into())));
        };

        stat.finished()?;

        if stage.reports {
            let log = stat.tasks.first().and_then(|id| self.tasks.get(id)).and_then(|task| task.outputs.get(LOG_NAME));

            match workflow.take(stage, log.map(|log| Report::read(log)).unwrap_or_default()) {
                Ok(true) => return Some((State::Skipped, None)),
                Ok(false) => {}
                Err(reason) => return Some((State::Failed, Some(reason.into()))),
            }
        }

        if stat.counts[FAILED] == 0 {
            return Some((State::Done, None));
        }

        let reason = stat
            .tasks
            .iter()
            .filter_map(|id| self.tasks.get(id))
            .find(|task| task.failed())
            .and_then(|task| task.outcome.clone());

        Some((State::Failed, reason))
    }

    fn workflow_change(&self, id: &str) -> Option<Change> {
        self.workflows.get(id).map(|workflow| Change::Workflow {
            cluster: self.id.clone(),
            id: id.to_string(),
            progress: workflow.progress(),
            changed: workflow.changed,
        })
    }
}

impl Store {
    /// Moves every open workflow of a cluster as far as it can go now.
    pub fn advance(&mut self, id: &str) {
        let Some(cluster) = self.get(id) else {
            return;
        };

        let open: Vec<String> =
            cluster.workflows.iter().filter(|(_, workflow)| !workflow.finished()).map(|(name, _)| name.clone()).collect();

        for name in open {
            self.advance_workflow(id, &name);
        }
    }

    fn advance_workflow(&mut self, id: &str, name: &str) {
        let Some(mut workflow) = self.get_mut(id).and_then(|cluster| cluster.workflows.remove(name)) else {
            return;
        };

        let mut queued = Vec::new();
        let mut moved = false;

        while self.step(id, name, &mut workflow, &mut queued) {
            moved = true;
        }

        let Some(cluster) = self.get_mut(id) else {
            return;
        };

        cluster.workflows.insert(name.to_string(), workflow);

        if !moved {
            return;
        }

        cluster.journal.record(|| {
            let tasks = queued.iter().filter_map(|task| cluster.new_task_change(*task));

            Change::Together(tasks.chain(cluster.workflow_change(name)).collect())
        });

        cluster.recount();

        if !queued.is_empty() {
            cluster.notify.notify_waiters();
        }
    }

    fn step(&mut self, id: &str, name: &str, workflow: &mut Workflow, queued: &mut Vec<u64>) -> bool {
        let spec = workflow.spec.clone();
        let mut moved = false;

        for stage in &spec.stages {
            let next = match workflow.state(&stage.name) {
                State::Running => self.get(id).and_then(|cluster| cluster.ended(name, stage, workflow)),
                State::Waiting => match workflow.decide(stage) {
                    Decision::Wait => None,
                    Decision::Skip => Some((State::Skipped, None)),
                    Decision::Run => self.start(id, name, workflow, stage, queued),
                },
                _ => None,
            };

            if let Some((state, reason)) = next {
                workflow.set(&stage.name, state, reason);
                moved = true;
            }
        }

        moved
    }

    /// Queues all the shards of a stage, or none. A stage without room waits for it until the retention time ends.
    fn start(
        &mut self,
        id: &str,
        name: &str,
        workflow: &mut Workflow,
        stage: &NewStage,
        queued: &mut Vec<u64>,
    ) -> Option<(State, Option<String>)> {
        let sent = self.hand_over(id, name, workflow, stage).and_then(|project| {
            let mut tasks = workflow.tasks(name, stage);

            for task in &mut tasks {
                task.project = project.clone();
            }

            let bytes = tasks.first().and_then(|task| serde_json::to_vec(task).ok()).map_or(0, |text| text.len() as u64);

            self.queue_all(id, tasks, bytes).map_err(refused)
        });

        match sent {
            Ok(ids) => {
                queued.extend(ids);

                Some((State::Running, None))
            }
            Err((status, reason))
                if status == StatusCode::UNPROCESSABLE_ENTITY || idle(workflow.changed) >= self.limits.retention =>
            {
                Some((State::Failed, Some(reason)))
            }
            Err((_, reason)) => {
                workflow.explain(&stage.name, &reason);

                None
            }
        }
    }

    /// Creates a workflow, or finds the one that the same request created before. The flag tells which.
    fn create_workflow(&mut self, id: &str, spec: NewWorkflow, sent: u64) -> Result<(String, bool), Refused> {
        if let Some(name) = self.workflow_of_request(id, &spec)? {
            return Ok((name, true));
        }

        let bad = |reason: String| (StatusCode::UNPROCESSABLE_ENTITY, reason);

        check(&spec).map_err(bad)?;

        let runnable = || spec.stages.iter().filter(|stage| stage.when != When::Never);

        if runnable().count() > self.limits.cluster_jobs {
            return Err(bad(format!("a cluster keeps at most {} jobs, and each stage is one", self.limits.cluster_jobs)));
        }

        if let Some(stage) = runnable().find(|stage| stage.shards as usize > self.limits.cluster_tasks) {
            return Err(bad(format!("stage {}: a cluster keeps at most {} tasks", stage.name, self.limits.cluster_tasks)));
        }

        for stage in runnable() {
            if let Some(project) = &stage.project {
                self.require_project(id, project)
                    .map_err(|(status, reason)| (status, format!("stage {}: {reason}", stage.name)))?;
            }
        }

        if let Some(cluster) = self.get(id) {
            for stage in runnable() {
                cluster
                    .place(&task(stage, ""))
                    .map_err(|(status, reason)| (status, format!("stage {}: {reason}", stage.name)))?;
            }
        }

        while self.get(id).is_some_and(|cluster| cluster.workflows.len() >= self.limits.cluster_jobs) {
            if !self.open(id).drop_finished_workflow(KEEP_FINISHED) {
                return Err(refused(TOO_MANY));
            }
        }

        let workflow = Workflow::new(spec, sent);

        self.make_room(id, workflow.size()).map_err(refused)?;

        let cluster = self.open(id);
        let mut number = millis(workflow.created);

        while cluster.workflows.contains_key(&format!("wf-{number}")) {
            number += 1;
        }

        let name = format!("wf-{number}");

        cluster.journal.record(|| Change::NewWorkflow {
            cluster: id.to_string(),
            id: name.clone(),
            spec: workflow.text(),
            progress: workflow.progress(),
            created: workflow.created,
        });

        cluster.workflows.insert(name.clone(), workflow);
        cluster.recount();

        self.advance_workflow(id, &name);

        Ok((name, false))
    }

    pub fn cancel_workflow(&mut self, id: &str, name: &str) -> Result<(), Denied> {
        let cluster = self.get_mut(id).ok_or(NO_WORKFLOW)?;
        let workflow = cluster.workflows.get_mut(name).ok_or(NO_WORKFLOW)?;

        if workflow.finished() {
            return Err(ENDED);
        }

        let spec = workflow.spec.clone();
        let running: Vec<String> = spec
            .stages
            .iter()
            .filter(|stage| workflow.state(&stage.name) == State::Running)
            .map(|stage| job(name, &stage.name))
            .collect();

        workflow.cancel();

        let cancelled: Vec<u64> = running.iter().flat_map(|job| cluster.cancel_job(job)).collect();

        cluster.journal.record(|| {
            let tasks = cancelled.iter().filter_map(|task| cluster.task_change(*task));

            Change::Together(tasks.chain(cluster.workflow_change(name)).collect())
        });

        cluster.recount();

        Ok(())
    }

    pub fn restore_workflow(&mut self, id: &str, name: String, text: [&str; 2], created: SystemTime, changed: SystemTime) {
        let [spec, progress] = text;

        match Workflow::restore(spec, progress, created, changed) {
            Ok(workflow) => {
                self.open(id).workflows.insert(name, workflow);
            }
            Err(error) => eprintln!("database: workflow {name} was skipped: {error}"),
        }
    }
}

pub async fn create(Shared(app): Shared<App>, Extension(caller): Extension<Caller>, body: Bytes) -> Response {
    let mut spec: NewWorkflow = match serde_json::from_slice(&body) {
        Ok(spec) => spec,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, format!("not a valid workflow: {error}")).into_response(),
    };

    let created = {
        let mut store = app.lock();

        store
            .sign_workflow(&caller.cluster, caller.application.as_deref(), &mut spec)
            .and_then(|()| store.create_workflow(&caller.cluster, spec, body.len() as u64))
    };

    let (id, repeated) = match created {
        Ok(created) => created,
        Err(refused) => return refused.into_response(),
    };

    match app.journal.saved().await {
        Ok(()) => Json(NewWorkflowResponse { id, repeated }).into_response(),
        Err(denied) => denied.into_response(),
    }
}

pub async fn list(Shared(app): Shared<App>, Extension(caller): Extension<Caller>) -> Json<Vec<WorkflowSummary>> {
    let store = app.lock();

    let Some(cluster) = store.get(&caller.cluster) else {
        return Json(Vec::new());
    };

    let sender = caller.application.as_deref();
    let mut found: Vec<_> = cluster
        .workflows
        .iter()
        .filter(|(_, workflow)| sender.is_none() || workflow.spec.application.as_deref() == sender)
        .collect();

    found.sort_by_key(|(_, workflow)| std::cmp::Reverse(workflow.created));
    found.truncate(RECENT);

    Json(found.into_iter().map(|(id, workflow)| workflow.summary(id)).collect())
}

pub async fn read(
    Shared(app): Shared<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<WorkflowInfo>, Denied> {
    app.lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.workflows.get(&id).map(|workflow| workflow.info(&id, &cluster.jobs)))
        .map(Json)
        .ok_or(NO_WORKFLOW)
}

pub async fn cancel(
    Shared(app): Shared<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<StatusCode, Denied> {
    app.lock().cancel_workflow(&caller.cluster, &id)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}
