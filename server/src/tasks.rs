use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use synapse_core::artifacts::Place;
use synapse_core::jobs::{ReadyJob, Wanted, NO_INPUT, NO_TASK};
use synapse_core::limits::{refused, Denied, Refused};
use synapse_protocol::{ModuleResponse, NewJob, NewJobResponse, NewTask, NewTaskResponse, TaskDetail};

use crate::auth::Caller;
use crate::digest::{digest, digesting};
use crate::{files, history, App};

const NO_MODULE: Denied = (StatusCode::NOT_FOUND, "no such module");
const NO_OUTPUT: Denied = (StatusCode::NOT_FOUND, "no such output");

pub async fn put_module(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<ModuleResponse>, Denied> {
    let sha = digest(&body).await?;

    app.cluster(&caller.cluster).lock().put_module(&caller.cluster, &sha, body)?;
    app.journal.saved().await?;

    Ok(Json(ModuleResponse { sha }))
}

pub async fn get_module(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(sha): Path<String>,
) -> Result<Bytes, Denied> {
    let kept = app
        .cluster(&caller.cluster)
        .lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.module(&sha, caller.key.as_deref()))
        .ok_or(NO_MODULE)?;

    let place = Place::Module {
        cluster: caller.cluster.clone(),
        sha,
    };

    files::read(&app, &caller, kept, place).await?.ok_or(NO_MODULE)
}

pub async fn create_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<NewTaskResponse>, Refused> {
    let text = body.clone();

    let spec: NewTask = digesting(&body, move || serde_json::from_slice(&text))
        .await
        .map_err(refused)?
        .map_err(|_| refused((StatusCode::UNPROCESSABLE_ENTITY, "not a valid task")))?;

    let (application, key) = (caller.application.as_deref(), spec.request_key.as_deref());

    history::recall_request(&app, &caller.cluster, application, &spec.job_id, key).await.map_err(refused)?;

    let (task_id, repeated, storage_left_bytes) = {
        let slot = app.cluster(&caller.cluster);
        let mut store = slot.lock();
        let (task_id, repeated) = store.submit_task(&caller.cluster, caller.application.as_deref(), spec, body.len() as u64)?;

        (task_id, repeated, store.storage_left(&caller.cluster))
    };

    app.journal.saved().await.map_err(refused)?;

    Ok(Json(NewTaskResponse {
        task_id,
        repeated,
        storage_left_bytes,
    }))
}

pub async fn create_job(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<NewJobResponse>, Refused> {
    let text = body.clone();

    let job = digesting(&body, move || {
        let job: NewJob = serde_json::from_slice(&text)
            .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, format!("not a valid list of tasks: {error}")))?;

        ReadyJob::new(job)
    })
    .await
    .map_err(refused)??;

    if let Some(first) = job.first() {
        let (application, key) = (caller.application.as_deref(), first.request_key.as_deref());

        history::recall_request(&app, &caller.cluster, application, &first.job_id, key).await.map_err(refused)?;
    }

    let (task_ids, repeated) =
        app.cluster(&caller.cluster).lock().submit_job(&caller.cluster, caller.application.as_deref(), job)?;

    app.journal.saved().await.map_err(refused)?;

    Ok(Json(NewJobResponse { task_ids, repeated }))
}

pub async fn put_input(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Task(id)).await?;

    app.cluster(&caller.cluster).lock().put_input(&caller.cluster, id, name, body)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

fn place(caller: &Caller, task: u64, output: bool, name: String) -> Place {
    Place::Task {
        cluster: caller.cluster.clone(),
        task,
        output,
        name,
    }
}

pub async fn get_input(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
) -> Result<Bytes, Denied> {
    let key = caller.key.as_deref();

    if key.is_none() {
        history::recall(&app, &caller.cluster, Wanted::Task(id)).await?;
    }

    let kept = app.cluster(&caller.cluster).lock().get(&caller.cluster).ok_or(NO_TASK)?.input(id, &name, key)?;

    files::read(&app, &caller, kept, place(&caller, id, false, name)).await?.ok_or(NO_INPUT)
}

pub async fn ready(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<StatusCode, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Task(id)).await?;

    app.cluster(&caller.cluster).lock().get_mut(&caller.cluster).ok_or(NO_TASK)?.send_task(id)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn release(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<StatusCode, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Task(id)).await?;

    app.cluster(&caller.cluster).lock().release_task(&caller.cluster, id)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn task_detail(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<Json<TaskDetail>, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Task(id)).await?;

    app.cluster(&caller.cluster).lock().get(&caller.cluster).and_then(|cluster| cluster.task_detail(id)).map(Json).ok_or(NO_TASK)
}

pub async fn get_output(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
) -> Result<Bytes, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Task(id)).await?;

    let kept = app
        .cluster(&caller.cluster)
        .lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.output(id, &name))
        .ok_or(NO_OUTPUT)?;

    files::read(&app, &caller, kept, place(&caller, id, true, name)).await?.ok_or(NO_OUTPUT)
}
