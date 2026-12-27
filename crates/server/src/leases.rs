use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use synapse_protocol::project::safe_path;
use synapse_protocol::{Completion, LEASE_SECS};

use crate::auth::Caller;
use crate::digest::digest;
use crate::limits::Denied;
use crate::store::{file_size, Status, Task, LOG_NAME};
use crate::{App, NOT_LEASED, NOT_YOURS, NO_AGENT, NO_TASK};

const MAX_OUTCOME: usize = 4096;

#[derive(Deserialize)]
pub struct NextQuery {
    agent_id: String,
    wait: Option<u64>,
}

pub async fn next_task(State(app): State<App>, Extension(caller): Extension<Caller>, Query(query): Query<NextQuery>) -> Response {
    let deadline = Instant::now() + Duration::from_secs(query.wait.unwrap_or(25).min(50));

    let notify = {
        let mut store = app.lock();

        let Some(cluster) = store.get_mut(&caller.cluster) else {
            return NO_AGENT.into_response();
        };

        if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
            return cluster.missing(&query.agent_id).into_response();
        }

        if let Some(agent) = cluster.agents.get_mut(&query.agent_id) {
            agent.paused = false;
        }

        cluster.notify.clone()
    };

    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let assignment = {
            let mut store = app.lock();

            let Some(cluster) = store.get_mut(&caller.cluster) else {
                return NO_AGENT.into_response();
            };

            if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
                return cluster.missing(&query.agent_id).into_response();
            }

            if cluster.agents.get(&query.agent_id).is_some_and(|agent| agent.paused) {
                return StatusCode::NO_CONTENT.into_response();
            }

            cluster.claim(&query.agent_id)
        };

        if let Some(assignment) = assignment {
            return match app.journal.saved().await {
                Ok(()) => Json(assignment).into_response(),
                Err(denied) => denied.into_response(),
            };
        }

        let remaining = deadline.saturating_duration_since(Instant::now());

        if remaining.is_zero() {
            return StatusCode::NO_CONTENT.into_response();
        }

        let _ = tokio::time::timeout(remaining.min(Duration::from_secs(1)), notified).await;
    }
}

#[derive(Deserialize)]
pub struct HeartbeatQuery {
    agent_id: String,
    attempt_id: u64,
}

pub async fn heartbeat(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Query(query): Query<HeartbeatQuery>,
) -> Result<StatusCode, Denied> {
    let mut store = app.lock();
    let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;

    if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
        return Err(NOT_YOURS);
    }

    if let Some(agent) = cluster.agents.get_mut(&query.agent_id) {
        agent.last_seen = Instant::now();
    }

    match &mut cluster.tasks.get_mut(&id).ok_or(NO_TASK)?.status {
        Status::Leased {
            agent,
            attempt,
            expires,
        } if *agent == query.agent_id && *attempt == query.attempt_id => {
            *expires = Instant::now() + Duration::from_secs(LEASE_SECS);

            Ok(StatusCode::OK)
        }
        _ => Err(NOT_LEASED),
    }
}

/// The attempt that sends an output. Older agents do not name it.
#[derive(Deserialize)]
pub struct OutputQuery {
    agent_id: Option<String>,
    attempt_id: Option<u64>,
}

impl OutputQuery {
    fn holds(&self, task: &Task) -> bool {
        let Status::Leased { agent, attempt, .. } = &task.status else {
            return false;
        };

        self.agent_id.as_ref().is_none_or(|id| id == agent) && self.attempt_id.is_none_or(|id| id == *attempt)
    }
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

    let wanted = app
        .lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.tasks.get(&id))
        .is_some_and(|task| task.spec.validate || (task.spec.command.is_some() && name != LOG_NAME));

    let digest = if wanted { Some(digest(&body).await?) } else { None };

    {
        let mut store = app.lock();
        let cluster = store.get(&caller.cluster).ok_or(NO_TASK)?;
        let task = cluster.tasks.get(&id).ok_or(NO_TASK)?;

        if !cluster.leased_to(task, &key) || !query.holds(task) {
            return Err(NOT_LEASED);
        }

        let replaced = if name == LOG_NAME { task.live.len() as u64 } else { 0 };

        store.make_room(&caller.cluster, file_size(&name, &body).saturating_sub(replaced))?;

        let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;
        cluster.record_file(id, "out", &name, &body);

        let task = cluster.tasks.get_mut(&id).ok_or(NO_TASK)?;

        if name == LOG_NAME {
            task.live = Default::default();
        }

        task.keep(name, body, digest);
        cluster.recount();
        cluster.readers.wake.notify_waiters();
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

fn text(value: &str) -> String {
    value.chars().filter(|letter| *letter != '\0').take(MAX_OUTCOME).collect()
}

pub async fn complete(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Json(completion): Json<Completion>,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;

        if !cluster.owns(caller.key.as_deref(), &completion.agent_id) {
            return Err(NOT_YOURS);
        }

        let task = cluster.tasks.get_mut(&id).ok_or(NO_TASK)?;

        let leased = matches!(
            &task.status,
            Status::Leased { agent, attempt, .. } if *agent == completion.agent_id && *attempt == completion.attempt_id
        );

        if !leased {
            return Err(NOT_LEASED);
        }

        task.outcome = Some(text(&completion.outcome));
        task.elapsed_ms = Some(completion.elapsed_ms);

        if let Some(agent) = cluster.agents.get_mut(&completion.agent_id) {
            task.agent = Some(text(&agent.request.name));
            agent.last_seen = Instant::now();
            agent.completed += u64::from(completion.completed);
        }

        if completion.completed {
            cluster.accept(id, &caller.key.unwrap_or_default());
        } else {
            task.log("failed", Some(&text(&completion.outcome)));
            task.fail(app.limits.retry_delay);
        }

        cluster.record_task(id);
        cluster.recount();
        cluster.notify.notify_waiters();
        cluster.readers.wake.notify_waiters();
        store.advance(&caller.cluster);
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}
