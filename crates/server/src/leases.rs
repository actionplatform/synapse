use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use synapse_protocol::project::safe_path;
use synapse_protocol::{Assignment, Completion, LEASE_SECS};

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

/// Refuses an agent id that is not of this caller, and tells why.
pub fn known(app: &App, caller: &Caller, agent_id: &str) -> Result<(), Denied> {
    let store = app.lock();
    let cluster = store.get(&caller.cluster).ok_or(NO_AGENT)?;

    cluster.owns(caller.key.as_deref(), agent_id).then_some(()).ok_or_else(|| cluster.missing(agent_id))
}

/// Waits for a task that the agent can take, for no longer than `wait` seconds.
pub async fn next(app: &App, caller: &Caller, agent_id: &str, wait: u64) -> Result<Option<Assignment>, Denied> {
    let deadline = Instant::now() + Duration::from_secs(wait);

    known(app, caller, agent_id)?;

    let notify = {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

        if let Some(agent) = cluster.agents.get_mut(agent_id) {
            agent.paused = false;
        }

        cluster.notify.clone()
    };

    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        known(app, caller, agent_id)?;

        let assignment = {
            let mut store = app.lock();
            let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

            if cluster.agents.get(agent_id).is_some_and(|agent| agent.paused) {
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
    pub agent_id: Option<String>,
    pub attempt_id: Option<u64>,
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

        if !task.leased(&completion.agent_id, completion.attempt_id) {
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
