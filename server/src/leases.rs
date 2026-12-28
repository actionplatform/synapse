use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use hyper::body::{Body, Frame, SizeHint};
use serde::Deserialize;
use synapse_core::jobs::{Sender, NO_TASK};
use synapse_core::limits::Denied;
use synapse_core::nodes::NO_AGENT;
use synapse_protocol::project::safe_path;
use synapse_protocol::{Assignment, Completion};
use tokio::sync::{watch, Notify};

use crate::auth::Caller;
use crate::digest::{digest, BodyDigest};
use crate::App;

#[derive(Deserialize)]
pub struct NextQuery {
    agent_id: String,
    wait: Option<u64>,
}

/// What tells a stream of the agent that some of its attempts stopped counting.
pub fn losses(app: &App, caller: &Caller, agent_id: &str) -> Result<watch::Receiver<()>, Denied> {
    let slot = app.cluster(&caller.cluster);
    let store = slot.lock();
    let cluster = store.get(&caller.cluster).ok_or(NO_AGENT)?;

    cluster.known(caller.key.as_deref(), agent_id)?;

    cluster.losses(agent_id)
}

/// Refuses an agent id that is not of this caller, and tells why.
fn known(app: &App, caller: &Caller, agent_id: &str) -> Result<(), Denied> {
    app.cluster(&caller.cluster).lock().get(&caller.cluster).ok_or(NO_AGENT)?.known(caller.key.as_deref(), agent_id)
}

/// The place of a waiting request, which it gives up when the caller goes away.
struct Seat<'a> {
    app: &'a App,
    cluster: &'a str,
    ticket: Option<u64>,
    wake: Arc<Notify>,
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        let Some(ticket) = self.ticket else {
            return;
        };

        if let Some(cluster) = self.app.cluster(self.cluster).lock().get_mut(self.cluster) {
            cluster.stand(ticket);
        }
    }
}

/// The lease of an assignment on its way to the agent. It is given back when the answer is dropped before it leaves.
pub struct Delivery {
    app: App,
    cluster: String,
    agent_id: String,
    place: (u64, u64),
    sent: bool,
}

impl Delivery {
    pub fn sent(&mut self) {
        self.sent = true;
    }
}

impl Drop for Delivery {
    fn drop(&mut self) {
        if self.sent {
            return;
        }

        if let Some(cluster) = self.app.cluster(&self.cluster).lock().get_mut(&self.cluster) {
            cluster.give_back(&self.agent_id, self.place);
        }
    }
}

/// The body of an answer that carries an assignment.
struct Handed {
    bytes: Option<Bytes>,
    delivery: Delivery,
}

impl Body for Handed {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(mut self: Pin<&mut Self>, _: &mut Context) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.delivery.sent();

        Poll::Ready(self.bytes.take().map(|bytes| Ok(Frame::data(bytes))))
    }

    fn is_end_stream(&self) -> bool {
        self.bytes.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.bytes.as_ref().map_or(0, |bytes| bytes.len() as u64))
    }
}

/// Waits for a task that the agent can take, for no longer than `wait` seconds.
pub async fn next(app: &App, caller: &Caller, agent_id: &str, wait: u64) -> Result<Option<(Assignment, Delivery)>, Denied> {
    let deadline = Instant::now() + Duration::from_secs(wait);

    known(app, caller, agent_id)?;
    app.cluster(&caller.cluster).lock().get_mut(&caller.cluster).ok_or(NO_AGENT)?.resume(agent_id);

    let mut seat: Option<Seat> = None;

    loop {
        let assignment = {
            let slot = app.cluster(&caller.cluster);
            let mut store = slot.lock();
            let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

            cluster.known(caller.key.as_deref(), agent_id)?;

            if cluster.paused(agent_id) || app.stopping() {
                return Ok(None);
            }

            let assignment = cluster.take(agent_id, seat.as_mut().and_then(|seat| seat.ticket.take()));

            if assignment.is_none() && Instant::now() < deadline {
                let (ticket, wake) = cluster.sit(agent_id);

                seat = Some(Seat {
                    app,
                    cluster: &caller.cluster,
                    ticket: Some(ticket),
                    wake,
                });
            }

            assignment
        };

        if let Some(assignment) = assignment {
            let delivery = Delivery {
                app: app.clone(),
                cluster: caller.cluster.clone(),
                agent_id: agent_id.into(),
                place: (assignment.task_id, assignment.attempt_id),
                sent: false,
            };

            app.journal.saved().await?;

            return Ok(Some((assignment, delivery)));
        }

        let Some(place) = seat.as_ref().filter(|seat| seat.ticket.is_some()) else {
            return Ok(None);
        };

        app.wait_until(deadline, place.wake.notified()).await;
    }
}

fn handed(assignment: &Assignment, delivery: Delivery) -> Response {
    let Ok(bytes) = serde_json::to_vec(assignment) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let body = Handed {
        bytes: Some(bytes.into()),
        delivery,
    };

    ([(CONTENT_TYPE, "application/json")], axum::body::Body::new(body)).into_response()
}

pub async fn next_task(State(app): State<App>, Extension(caller): Extension<Caller>, Query(query): Query<NextQuery>) -> Response {
    match next(&app, &caller, &query.agent_id, query.wait.unwrap_or(25).min(50)).await {
        Ok(Some((assignment, delivery))) => handed(&assignment, delivery),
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
    let slot = app.cluster(&caller.cluster);
    let mut store = slot.lock();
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
    proved: Option<Extension<BodyDigest>>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    if !safe_path(&name) {
        return Err((StatusCode::BAD_REQUEST, "bad output name"));
    }

    let key = caller.key.unwrap_or_default();
    let wanted = app.cluster(&caller.cluster).lock().get(&caller.cluster).is_some_and(|cluster| cluster.compares(id, &name));

    let digest = match proved {
        _ if !wanted => None,
        Some(Extension(BodyDigest(digest))) => Some(digest),
        None => Some(digest(&body).await?),
    };

    let sender = Sender {
        agent_id: query.agent_id,
        attempt_id: query.attempt_id,
    };

    app.cluster(&caller.cluster).lock().put_output(&caller.cluster, &key, id, &sender, (name, body, digest))?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn complete(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Json(completion): Json<Completion>,
) -> Result<StatusCode, Denied> {
    app.cluster(&caller.cluster).lock().complete(&caller.cluster, caller.key.as_deref(), id, &completion)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}
