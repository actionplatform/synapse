use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;

use crate::auth::Caller;
use crate::history::{self, ChunkQuery, LogChunk};
use crate::limits::Denied;
use crate::store::{Status, LOG_NAME};
use crate::{App, NOT_LEASED, NOT_YOURS, NO_TASK};

#[derive(Deserialize)]
pub struct LogQuery {
    agent_id: String,
    attempt_id: u64,
    offset: u64,
}

pub async fn append_log(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Query(query): Query<LogQuery>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    let mut store = app.lock();
    let cluster = store.get(&caller.cluster).ok_or(NO_TASK)?;

    if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
        return Err(NOT_YOURS);
    }

    let task = cluster.tasks.get(&id).ok_or(NO_TASK)?;

    let leased = matches!(
        &task.status,
        Status::Leased { agent, attempt, .. } if *agent == query.agent_id && *attempt == query.attempt_id
    );

    if !leased {
        return Err(NOT_LEASED);
    }

    let growth = task.live.growth(body.len());

    store.make_room(&caller.cluster, growth)?;

    let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;
    let task = cluster.tasks.get_mut(&id).ok_or(NO_TASK)?;

    task.live.append(query.offset, &body);
    cluster.recount();

    Ok(StatusCode::OK)
}

pub async fn get_log(State(app): State<App>, Extension(caller): Extension<Caller>, Path(id): Path<u64>) -> Result<Bytes, Denied> {
    let store = app.lock();
    let task = store.get(&caller.cluster).and_then(|cluster| cluster.tasks.get(&id)).ok_or(NO_TASK)?;

    Ok(match task.outputs.get(LOG_NAME) {
        Some(log) => log.clone(),
        None => Bytes::copy_from_slice(task.live.bytes()),
    })
}

pub async fn history_log(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((job, id)): Path<(String, u64)>,
    Query(query): Query<ChunkQuery>,
) -> Result<Json<LogChunk>, Denied> {
    let store = app.lock();
    let task = store
        .get(&caller.cluster)
        .and_then(|cluster| cluster.tasks.get(&id))
        .filter(|task| task.spec.job_id == job)
        .ok_or(NO_TASK)?;

    Ok(Json(match task.outputs.get(LOG_NAME) {
        Some(log) => history::chunk(log, 0, &query),
        None => history::chunk(task.live.bytes(), task.live.start(), &query),
    }))
}
