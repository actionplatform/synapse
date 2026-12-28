use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use synapse_core::jobs::{Sender, NO_TASK};
use synapse_core::limits::Denied;
use synapse_core::nodes::NO_AGENT;
use synapse_protocol::project::safe_path;
use synapse_protocol::{Assignment, Completion};

use crate::auth::Caller;
use crate::digest::digest;
use crate::App;

#[derive(Deserialize)]
pub struct NextQuery {
    agent_id: String,
    wait: Option<u64>,
}

/// Refuses an agent id that is not of this caller, and tells why.
pub fn known(app: &App, caller: &Caller, agent_id: &str) -> Result<(), Denied> {
    app.lock().get(&caller.cluster).ok_or(NO_AGENT)?.known(caller.key.as_deref(), agent_id)
}

/// Waits for a task that the agent can take, for no longer than `wait` seconds.
pub async fn next(app: &App, caller: &Caller, agent_id: &str, wait: u64) -> Result<Option<Assignment>, Denied> {
    let deadline = Instant::now() + Duration::from_secs(wait);

    known(app, caller, agent_id)?;

    let notify = {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

        cluster.resume(agent_id);

        cluster.notify.clone()
    };

    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let assignment = {
            let mut store = app.lock();
            let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

            cluster.known(caller.key.as_deref(), agent_id)?;

            if cluster.paused(agent_id) {
                return Ok(None);
            }

            cluster.claim(agent_id)
        };

        if assignment.is_some() {
            app.journal.saved().await?;

            return Ok(assignment);
        }

        let remaining = deadline.saturating_duration_since(Instant::now());

        if remaining.is_zero() {
            return Ok(None);
        }

        let _ = tokio::time::timeout(remaining.min(Duration::from_secs(1)), notified).await;
    }
}

pub async fn next_task(State(app): State<App>, Extension(caller): Extension<Caller>, Query(query): Query<NextQuery>) -> Response {
    match next(&app, &caller, &query.agent_id, query.wait.unwrap_or(25).min(50)).await {
        Ok(Some(assignment)) => Json(assignment).into_response(),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(denied) => denied.into_response(),
    }
}

#[derive(Deserialize)]
pub struct HeartbeatQuery {
    pub agent_id: String,
    pub attempt_id: u64,
}

pub async fn heartbeat(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Query(query): Query<HeartbeatQuery>,
) -> Result<StatusCode, Denied> {
    let mut store = app.lock();
    let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;

    cluster.beat(id, caller.key.as_deref(), &query.agent_id, query.attempt_id)?;

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
pub struct OutputQuery {
    pub agent_id: Option<String>,
    pub attempt_id: Option<u64>,
}

pub async fn put_output(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
    Query(query): Query<OutputQuery>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    if !safe_path(&name) {
        return Err((StatusCode::BAD_REQUEST, "bad output name"));
    }

    let key = caller.key.unwrap_or_default();
    let wanted = app.lock().get(&caller.cluster).is_some_and(|cluster| cluster.compares(id, &name));
    let digest = if wanted { Some(digest(&body).await?) } else { None };

    let sender = Sender {
        agent_id: query.agent_id,
        attempt_id: query.attempt_id,
    };

    app.lock().put_output(&caller.cluster, &key, id, &sender, (name, body, digest))?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn complete(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Json(completion): Json<Completion>,
) -> Result<StatusCode, Denied> {
    app.lock().complete(&caller.cluster, caller.key.as_deref(), id, &completion)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}
