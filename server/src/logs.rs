use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use synapse_core::jobs::{chunk, excerpt, ChunkQuery, LogChunk, Wanted, NO_TASK};
use synapse_core::limits::Denied;

use crate::auth::Caller;
use crate::digest::digesting;
use crate::{history, App};

const MAX_WAIT_SECS: u64 = 25;

#[derive(Deserialize)]
pub struct LogQuery {
    pub agent_id: String,
    pub attempt_id: u64,
    pub offset: u64,
}

pub async fn append_log(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Query(query): Query<LogQuery>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    let attempt = (query.agent_id.as_str(), query.attempt_id);

    app.cluster(&caller.cluster).lock().append_log(&caller.cluster, caller.key.as_deref(), id, attempt, (query.offset, &body))?;

    Ok(StatusCode::OK)
}

pub async fn get_log(State(app): State<App>, Extension(caller): Extension<Caller>, Path(id): Path<u64>) -> Result<Bytes, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Task(id)).await?;
    history::recall_log(&app, &caller.cluster, id).await?;

    app.cluster(&caller.cluster).lock().get(&caller.cluster).ok_or(NO_TASK)?.log(id)
}

pub async fn history_log(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((job, id)): Path<(String, u64)>,
    Query(query): Query<ChunkQuery>,
) -> Result<Json<LogChunk>, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Job(job.clone())).await?;
    history::recall_log(&app, &caller.cluster, id).await?;

    let deadline = Instant::now() + Duration::from_secs(query.wait.unwrap_or(0).min(MAX_WAIT_SECS));

    let (readers, wake) = {
        let slot = app.cluster(&caller.cluster);
        let store = slot.lock();
        let cluster = store.get(&caller.cluster).ok_or(NO_TASK)?;

        (cluster.readers.clone(), cluster.log_wake(&job, id)?)
    };

    let seat = readers.seats.try_acquire();

    let (data, first, total) = loop {
        let woken = wake.notified();
        tokio::pin!(woken);
        woken.as_mut().enable();

        let remaining = deadline.saturating_duration_since(Instant::now());

        {
            let slot = app.cluster(&caller.cluster);
            let store = slot.lock();
            let (data, first, running) = store.get(&caller.cluster).ok_or(NO_TASK)?.log_tail(&job, id)?;
            let total = first + data.len() as u64;
            let seen = query.reached() == Some(total);

            if !seen || !running || remaining.is_zero() || seat.is_err() || app.stopping() {
                if !query.errors {
                    return Ok(Json(chunk(data, first, &query)));
                }

                break (Bytes::copy_from_slice(data), first, total);
            }
        }

        app.wait_until(deadline, woken).await;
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
