use std::time::SystemTime;

use http::StatusCode;
use synapse_protocol::workflow::{NewWorkflow, When, WorkflowInfo, WorkflowSummary};

use super::workflow::{check, job, task, State, Workflow};
use crate::accounts::Signatory;
use crate::journal::Change;
use crate::limits::{refused, Denied, Refused};
use crate::state::{key, millis, same, sent, Cluster, Store, KEEP_FINISHED};

const RECENT: usize = 50;

pub const NO_WORKFLOW: Denied = (StatusCode::NOT_FOUND, "no such workflow");
const ENDED: Denied = (StatusCode::CONFLICT, "the workflow already ended");
pub(crate) const NOT_ENDED: Denied = (StatusCode::CONFLICT, "the workflow has not ended: cancel it, or wait for its end");
const TOO_MANY: Denied = (StatusCode::TOO_MANY_REQUESTS, "this cluster has reached its workflow limit");

/// A workflow that was checked and written as text, which takes no lock.
pub struct ReadyWorkflow {
    workflow: Workflow,
    text: String,
}

impl ReadyWorkflow {
    /// Applies the rules of who sends a workflow of `sent` bytes and checks it.
    pub fn new(mut spec: NewWorkflow, signatory: Option<&Signatory>, sent: u64) -> Result<Self, Refused> {
        spec.application = None;

        if let Some(signatory) = signatory {
            signatory.sign(&mut spec)?;
        }

        check(&spec).map_err(|reason| (StatusCode::UNPROCESSABLE_ENTITY, reason))?;

        let workflow = Workflow::new(spec, sent);

        Ok(Self {
            text: workflow.text(),
            workflow,
        })
    }
}

impl Cluster {
    /// The last workflows, those of one application when it asks.
    pub fn recent_workflows(&self, sender: Option<&str>) -> Vec<WorkflowSummary> {
        let mut found: Vec<_> = self
            .workflows
            .iter()
            .filter(|(_, workflow)| sender.is_none() || workflow.spec.application.as_deref() == sender)
            .collect();

        found.sort_by_key(|(_, workflow)| std::cmp::Reverse(workflow.created));
        found.truncate(RECENT);

        found.into_iter().map(|(id, workflow)| workflow.summary(id)).collect()
    }

    fn add_workflow(&mut self, name: String, workflow: Workflow) {
        if let Some(sent) = sent(&workflow.spec.application, &workflow.spec.request_key) {
            self.workflow_keys.entry(sent).or_insert_with(|| name.clone());
        }

        self.workflows.insert(name, workflow);
    }

    pub(crate) fn new_workflow_change(&self, id: &str, text: impl FnOnce(&Workflow) -> String) -> Option<Change> {
        self.workflows.get(id).map(|workflow| Change::NewWorkflow {
            cluster: self.id.clone(),
            id: id.to_string(),
            spec: text(workflow),
            progress: workflow.progress(),
            created: workflow.created,
        })
    }

    pub fn workflow_info(&self, id: &str) -> Option<WorkflowInfo> {
        self.workflows.get(id).map(|workflow| workflow.info(id, &self.jobs))
    }
}

impl Store {
    /// The workflow that an earlier request with the same key created.
    pub fn workflow_of_request(&self, id: &str, spec: &NewWorkflow) -> Result<Option<String>, Refused> {
        key(spec.request_key.as_deref())?;

        let kept = sent(&spec.application, &spec.request_key)
            .zip(self.get(id))
            .and_then(|(sent, cluster)| cluster.workflows.get_key_value(cluster.workflow_keys.get(&sent)?));

        let Some((name, workflow)) = kept else {
            return Ok(None);
        };

        same(spec, workflow.spec.as_ref()).map(|()| Some(name.clone()))
    }

    /// Creates a workflow, or finds the one that the same request created before. The flag tells which.
    fn create_workflow(&mut self, id: &str, ready: ReadyWorkflow) -> Result<(String, bool), Refused> {
        let ReadyWorkflow { workflow, text } = ready;
        let spec = workflow.spec.clone();

        if let Some(name) = self.workflow_of_request(id, &spec)? {
            return Ok((name, true));
        }

        let bad = |reason: String| (StatusCode::UNPROCESSABLE_ENTITY, reason);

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

        self.make_room(id, workflow.size()).map_err(refused)?;

        let cluster = self.open(id);
        let mut number = millis(workflow.created);

        while cluster.workflows.contains_key(&format!("wf-{number}")) {
            number += 1;
        }

        let name = format!("wf-{number}");

        cluster.add_workflow(name.clone(), workflow);
        cluster.journal.record(|| Change::Together(cluster.new_workflow_change(&name, |_| text).into_iter().collect()));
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

        let cancelled: Vec<u64> = running.iter().flat_map(|job| cluster.end_job(job)).collect();

        cluster.journal.record(|| {
            let tasks = cancelled.iter().filter_map(|task| cluster.task_change(*task));

            Change::Together(tasks.chain(cluster.workflow_change(name)).collect())
        });

        cluster.drop_copies(name);
        cluster.recount();

        Ok(())
    }

    pub fn restore_workflow(&mut self, id: &str, name: String, text: [&str; 2], created: SystemTime, changed: SystemTime) {
        let [spec, progress] = text;

        match Workflow::restore(spec, progress, created, changed) {
            Ok(workflow) => self.open(id).add_workflow(name, workflow),
            Err(error) => tracing::warn!("database: workflow {name} was skipped: {error}"),
        }
    }

    /// Creates a workflow, or finds the one that the same request created before, when who sends it may still send work.
    pub fn submit_workflow(&mut self, id: &str, ready: ReadyWorkflow) -> Result<(String, bool), Refused> {
        if let Some(name) = &ready.workflow.spec.application {
            self.application(id, name)?;
        }

        self.create_workflow(id, ready)
    }
}
