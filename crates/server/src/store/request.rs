use axum::http::StatusCode;
use serde::Serialize;
use synapse_protocol::workflow::NewWorkflow;
use synapse_protocol::NewTask;

use super::Store;
use crate::limits::{refused, Denied, Refused};
use crate::MAX_NAME;

const BAD_KEY: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "a request key has 1 to 255 bytes");
const OTHER: Denied = (StatusCode::CONFLICT, "this request key was used for something else");

/// Whether the request is the one that was kept, when both have the same key.
fn same<T: Serialize>(sent: &T, kept: &T) -> Result<(), Refused> {
    if serde_json::to_vec(sent).ok() == serde_json::to_vec(kept).ok() {
        return Ok(());
    }

    Err(refused(OTHER))
}

fn key(text: Option<&str>) -> Result<Option<&str>, Refused> {
    match text {
        Some(key) if key.is_empty() || key.len() > MAX_NAME || key.contains('\0') => Err(refused(BAD_KEY)),
        key => Ok(key),
    }
}

impl Store {
    /// The task that an earlier request with the same key created.
    pub(super) fn task_of_request(&self, id: &str, spec: &NewTask) -> Result<Option<u64>, Refused> {
        let Some((key, cluster)) = key(spec.request_key.as_deref())?.zip(self.get(id)) else {
            return Ok(None);
        };

        let Some((task_id, task)) = cluster
            .tasks
            .iter()
            .find(|(_, task)| task.spec.request_key.as_deref() == Some(key) && task.spec.application == spec.application)
        else {
            return Ok(None);
        };

        same(spec, &task.spec).map(|()| Some(*task_id))
    }

    /// The workflow that an earlier request with the same key created.
    pub fn workflow_of_request(&self, id: &str, spec: &NewWorkflow) -> Result<Option<String>, Refused> {
        let Some((key, cluster)) = key(spec.request_key.as_deref())?.zip(self.get(id)) else {
            return Ok(None);
        };

        let kept = cluster.workflows.iter().find(|(_, workflow)| {
            workflow.spec.request_key.as_deref() == Some(key) && workflow.spec.application == spec.application
        });

        let Some((name, workflow)) = kept else {
            return Ok(None);
        };

        same(spec, workflow.spec.as_ref()).map(|()| Some(name.clone()))
    }
}
