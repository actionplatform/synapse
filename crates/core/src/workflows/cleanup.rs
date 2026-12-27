use std::collections::HashSet;
use std::time::Duration;

use super::workflow::{job, State};
use crate::journal::Change;
use crate::state::{idle, Cluster};

impl Cluster {
    /// The jobs whose files a stage that has not started will read.
    pub(crate) fn awaited_jobs(&self) -> HashSet<String> {
        self.workflows
            .iter()
            .flat_map(|(id, workflow)| {
                let waiting = workflow.spec.stages.iter().filter(|stage| workflow.state(&stage.name) == State::Waiting);

                waiting.flat_map(|stage| &stage.files_from).map(|need| job(id, need))
            })
            .collect()
    }

    pub fn drop_finished_workflow(&mut self, age: Duration) -> bool {
        let oldest = self
            .workflows
            .iter()
            .filter(|(_, workflow)| workflow.finished() && idle(workflow.changed) >= age)
            .min_by_key(|(_, workflow)| workflow.changed)
            .map(|(id, _)| id.clone());

        let Some(id) = oldest else {
            return false;
        };

        self.workflows.remove(&id);
        self.recount();

        self.journal.record(|| Change::DropWorkflow {
            cluster: self.id.clone(),
            id,
        });

        true
    }
}
