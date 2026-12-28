use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use synapse_core::jobs::Wanted;
use synapse_core::limits::{refused, Denied, Refused};
use synapse_core::workflows::{ReadyWorkflow, NO_WORKFLOW};
use synapse_protocol::workflow::{NewWorkflow, NewWorkflowResponse, WorkflowInfo, WorkflowSummary};
use synapse_protocol::FreedStorage;

use crate::auth::Caller;
use crate::digest::digesting;
use crate::{history, App};

pub async fn create(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<NewWorkflowResponse>, Refused> {
    let signatory = app.cluster(&caller.cluster).lock().signatory(&caller.cluster, caller.application.as_deref())?;
    let text = body.clone();

    let workflow = digesting(&body, move || {
        let spec: NewWorkflow = serde_json::from_slice(&text)
            .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, format!("not a valid workflow: {error}")))?;

        ReadyWorkflow::new(spec, signatory.as_ref(), text.len() as u64)
    })
    .await
    .map_err(refused)??;

    let (id, repeated, storage_left_bytes) = {
        let slot = app.cluster(&caller.cluster);
        let mut store = slot.lock();
        let (id, repeated) = store.submit_workflow(&caller.cluster, workflow)?;

        (id, repeated, store.storage_left(&caller.cluster))
    };

    app.journal.saved().await.map_err(refused)?;

    Ok(Json(NewWorkflowResponse {
        id,
        repeated,
        storage_left_bytes,
    }))
}

pub async fn list(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<Vec<WorkflowSummary>> {
    let slot = app.cluster(&caller.cluster);
    let store = slot.lock();
    let sender = caller.application.as_deref();

    Json(store.get(&caller.cluster).map(|cluster| cluster.recent_workflows(sender)).unwrap_or_default())
}

pub async fn read(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<WorkflowInfo>, Denied> {
    app.cluster(&caller.cluster)
        .lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.workflow_info(&id))
        .map(Json)
        .ok_or(NO_WORKFLOW)
}

pub async fn cancel(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<StatusCode, Denied> {
    app.cluster(&caller.cluster).lock().cancel_workflow(&caller.cluster, &id)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn free(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<FreedStorage>, Denied> {
    let stages =
        app.cluster(&caller.cluster).lock().get(&caller.cluster).map(|cluster| cluster.stage_jobs(&id)).unwrap_or_default();

    for job in stages {
        history::recall(&app, &caller.cluster, Wanted::Job(job)).await?;
    }

    let freed_bytes = app.cluster(&caller.cluster).lock().free_workflow(&caller.cluster, &id)?;

    app.journal.saved().await?;

    Ok(Json(FreedStorage { freed_bytes }))
}
