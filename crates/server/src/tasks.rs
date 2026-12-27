use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use synapse_protocol::identity::safe_name;
use synapse_protocol::{ModuleResponse, NewTask, NewTaskResponse, TaskDetail};

use crate::auth::Caller;
use crate::digest::digest;
use crate::limits::Denied;
use crate::store::{file_size, Status};
use crate::{App, MAX_NAME, NO_TASK};

pub fn good_name(name: &str) -> bool {
    safe_name(name) && name.len() <= MAX_NAME && !name.contains('\0')
}

pub async fn put_module(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<ModuleResponse>, Denied> {
    let sha = digest(&body).await?;

    app.lock().put_module(&caller.cluster, &sha, body)?;
    app.journal.saved().await?;

    Ok(Json(ModuleResponse { sha }))
}

pub async fn get_module(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(sha): Path<String>,
) -> Result<Bytes, Denied> {
    app.lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.module(&sha, caller.key.as_deref()))
        .ok_or((StatusCode::NOT_FOUND, "no such module"))
}

pub async fn create_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> axum::response::Result<Json<NewTaskResponse>> {
    let mut spec: NewTask = serde_json::from_slice(&body).map_err(|_| (StatusCode::UNPROCESSABLE_ENTITY, "not a valid task"))?;

    if spec.job_id.is_empty() || spec.job_id.len() > MAX_NAME || spec.job_id.contains('\0') {
        return Err((StatusCode::BAD_REQUEST, "bad job id").into());
    }

    if !spec.input_names.iter().all(|name| good_name(name)) {
        return Err((StatusCode::BAD_REQUEST, "bad input name").into());
    }

    let (task_id, repeated) = {
        let mut store = app.lock();

        store.sign_task(&caller.cluster, caller.application.as_deref(), &mut spec)?;
        store.create_task(&caller.cluster, spec, body.len() as u64)?
    };

    app.journal.saved().await?;

    Ok(Json(NewTaskResponse { task_id, repeated }))
}

pub async fn put_input(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let task = store.get(&caller.cluster).and_then(|cluster| cluster.tasks.get(&id)).ok_or(NO_TASK)?;

        if !matches!(task.status, Status::Staging) {
            return Err((StatusCode::CONFLICT, "the task no longer takes inputs"));
        }

        if !task.spec.input_names.contains(&name) {
            return Err((StatusCode::BAD_REQUEST, "the task does not declare this input"));
        }

        store.make_room(&caller.cluster, file_size(&name, &body))?;

        let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;
        cluster.record_file(id, "in", &name, &body);

        let task = cluster.tasks.get_mut(&id).ok_or(NO_TASK)?;
        task.inputs.insert(name, body);
        cluster.recount();
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn get_input(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
) -> Result<Bytes, Denied> {
    let store = app.lock();
    let cluster = store.get(&caller.cluster).ok_or(NO_TASK)?;
    let task = cluster.tasks.get(&id).ok_or(NO_TASK)?;

    if caller.key.as_deref().is_some_and(|key| !cluster.leased_to(task, key)) {
        return Err(NO_TASK);
    }

    task.inputs.get(&name).cloned().ok_or((StatusCode::NOT_FOUND, "no such input"))
}

pub async fn ready(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;
        let task = cluster.tasks.get_mut(&id).ok_or(NO_TASK)?;

        if !matches!(task.status, Status::Staging) {
            return Err((StatusCode::CONFLICT, "the task was already sent"));
        }

        if !task.spec.input_names.iter().all(|name| task.inputs.contains_key(name)) {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "an input is missing"));
        }

        task.log("queued", None);
        task.set(Status::Pending);
        cluster.record_task(id);
        cluster.notify.notify_waiters();
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn release(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;

        if !cluster.tasks.contains_key(&id) {
            return Err(NO_TASK);
        }

        if !cluster.free(id) {
            return Err((StatusCode::CONFLICT, "the task is not in quarantine"));
        }
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn task_detail(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<Json<TaskDetail>, Denied> {
    app.lock().get(&caller.cluster).and_then(|cluster| cluster.task_detail(id)).map(Json).ok_or(NO_TASK)
}

pub async fn get_output(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
) -> Result<Bytes, Denied> {
    app.lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.tasks.get(&id))
        .and_then(|task| task.outputs.get(&name).cloned())
        .ok_or((StatusCode::NOT_FOUND, "no such output"))
}
