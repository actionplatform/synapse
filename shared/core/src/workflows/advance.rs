use http::StatusCode;
use synapse_protocol::workflow::NewStage;

use super::workflow::{job, Decision, Report, State, Workflow};
use crate::jobs::{FAILED, LOG_NAME};
use crate::journal::Change;
use crate::limits::refused;
use crate::state::{idle, Cluster, Store};

impl Cluster {
    /// How a started stage ended, or nothing while its tasks go on.
    fn ended(&self, id: &str, stage: &NewStage, workflow: &mut Workflow) -> Option<(State, Option<String>)> {
        let Some(stat) = self.jobs.get(&job(id, &stage.name)) else {
            return Some((State::Failed, Some("the server no longer holds its job".into())));
        };

        stat.finished()?;

        if stage.reports {
            let log = stat.tasks.first().and_then(|id| self.tasks.get(id)).and_then(|task| task.outputs.get(LOG_NAME)?.here());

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

    /// Lets the workflow of a job that ended go on.
    pub(crate) fn job_ended(&mut self, job: &str) {
        let number = job.strip_prefix("wf-").and_then(|rest| rest.split_once('-')).map(|(number, _)| number);

        let Some(name) = number.map(|number| format!("wf-{number}")) else {
            return;
        };

        if self.workflows.get(&name).is_some_and(|workflow| !workflow.finished()) {
            self.moving.insert(name);
        }
    }

    pub(crate) fn workflow_change(&self, id: &str) -> Option<Change> {
        self.workflows.get(id).map(|workflow| Change::Workflow {
            cluster: self.id.clone(),
            id: id.to_string(),
            progress: workflow.progress(),
            changed: workflow.changed,
        })
    }
}

impl Store {
    /// Moves the workflows of a cluster that have a reason to go on as far as they can go now.
    pub fn advance(&mut self, id: &str) {
        let Some(cluster) = self.get_mut(id) else {
            return;
        };

        for name in std::mem::take(&mut cluster.moving) {
            self.advance_workflow(id, &name);
        }
    }

    pub(crate) fn advance_workflow(&mut self, id: &str, name: &str) {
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
            cluster.recount();

            return;
        }

        cluster.journal.record(|| {
            let tasks = queued.iter().filter_map(|task| cluster.new_task_change(*task));

            Change::Together(tasks.chain(cluster.workflow_change(name)).collect())
        });

        cluster.drop_copies(name);
        cluster.recount();

        if !queued.is_empty() {
            cluster.offer();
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
                self.open(id).moving.insert(name.to_string());

                None
            }
        }
    }
}
