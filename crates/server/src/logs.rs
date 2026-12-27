use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;

use crate::auth::Caller;
use crate::digest::digesting;
use crate::excerpt::excerpt;
use crate::history::{self, ChunkQuery, LogChunk};
use crate::limits::Denied;
use crate::store::{Status, Task, LOG_NAME};
use crate::{App, NOT_LEASED, NOT_YOURS, NO_TASK};

const MAX_WAIT_SECS: u64 = 25;
const RECHECK: Duration = Duration::from_secs(1);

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
    cluster.readers.wake.notify_waiters();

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

fn tail(task: &Task) -> (&[u8], u64) {
    match task.outputs.get(LOG_NAME) {
        Some(log) => (log, 0),
        None => (task.live.bytes(), task.live.start()),
    }
}

pub async fn history_log(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((job, id)): Path<(String, u64)>,
    Query(query): Query<ChunkQuery>,
) -> Result<Json<LogChunk>, Denied> {
    let deadline = Instant::now() + Duration::from_secs(query.wait.unwrap_or(0).min(MAX_WAIT_SECS));
    let readers = app.lock().get(&caller.cluster).ok_or(NO_TASK)?.readers.clone();
    let seat = readers.seats.try_acquire();

    let (data, first, total) = loop {
        let woken = readers.wake.notified();
        tokio::pin!(woken);
        woken.as_mut().enable();

        let remaining = deadline.saturating_duration_since(Instant::now());

        {
            let store = app.lock();
            let task = store
                .get(&caller.cluster)
                .and_then(|cluster| cluster.tasks.get(&id))
                .filter(|task| task.spec.job_id == job)
                .ok_or(NO_TASK)?;

            let (data, first) = tail(task);
            let total = first + data.len() as u64;
            let seen = query.reached() == Some(total);
            let running = matches!(task.status, Status::Leased { .. });

            if !seen || !running || remaining.is_zero() || seat.is_err() {
                if !query.errors {
                    return Ok(Json(history::chunk(data, first, &query)));
                }

                break (Bytes::copy_from_slice(data), first, total);
            }
        }

        let _ = tokio::time::timeout(remaining.min(RECHECK), woken).await;
    };

    let lines = data.clone();
    let size = query.size();
    let text = digesting(&data, move || excerpt(&lines, size)).await?;

    Ok(Json(LogChunk {
        start: first,
        end: total,
        first,
        total,
        text,
    }))
}
