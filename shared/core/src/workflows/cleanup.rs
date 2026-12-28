use std::collections::HashSet;
use std::time::Duration;

use super::create::{NOT_ENDED, NO_WORKFLOW};
use super::workflow::{job, State, OPEN};
use crate::jobs::AWAY;
use crate::journal::Change;
use crate::limits::Denied;
use crate::state::{idle, sent, Cluster, Store};

impl Cluster {
    /// The jobs whose files a stage that has not started will read.
    pub(crate) fn awaited_jobs(&self) -> HashSet<String> {
        self.workflows
            .of(OPEN)
            .flat_map(|(id, workflow)| {
                let waiting = workflow.spec.stages.iter().filter(|stage| workflow.state(&stage.name) == State::Waiting);

                waiting.flat_map(|stage| &stage.files_from).map(|need| job(id, need))
            })
            .collect()
    }

    pub fn drop_finished_workflow(&mut self, age: Duration) -> bool {
        self.workflows.settle();

        let oldest = self.workflows.oldest(0).next().filter(|(changed, _)| idle(*changed) >= age);

        let Some(id) = oldest.map(|(_, id)| id.clone()) else {
            return false;
        };

        let key = self.workflows.remove(&id).and_then(|workflow| sent(&workflow.spec.application, &workflow.spec.request_key));

        if let Some(key) = key.filter(|key| self.workflow_keys.get(key) == Some(&id)) {
            self.workflow_keys.remove(&key);
        }

        self.recount();

        self.journal.record(|| Change::DropWorkflow {
            cluster: self.id.clone(),
            id,
        });

        true
    }
}

impl Store {
    /// Deletes the files that the stages of a finished workflow left, and answers how many bytes that gave back.
    pub fn free_workflow(&mut self, id: &str, name: &str) -> Result<u64, Denied> {
        let cluster = self.get(id).ok_or(NO_WORKFLOW)?;
        let workflow = cluster.workflows.get(name).ok_or(NO_WORKFLOW)?;

        if !workflow.finished() {
            return Err(NOT_ENDED);
        }

        if cluster.stage_jobs(name).iter().any(|job| cluster.jobs.is_away(job)) {
            return Err(AWAY);
        }

        let spec = workflow.spec.clone();

        Ok(self.freeing(id, |cluster| {
            for stage in &spec.stages {
                cluster.drop_files(&job(name, &stage.name));
            }

            cluster.drop_copies(name);
        }))
    }
}
