use std::collections::HashSet;
use std::iter;
use std::pin::Pin;
use std::time::{Duration, Instant};

use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{StatusCode, Version};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use bytes::Bytes;
use futures_util::{stream, Stream};
use synapse_core::jobs::NOT_LEASED;
use synapse_core::journal;
use synapse_core::limits::Denied;
use synapse_link::wire::agent_server::{Agent, AgentServer};
use synapse_link::wire::{
    read_request, work_reply, work_request, Answer, Attempt, Frame, Lease, LogPart, Offer, Output, Part, ReadRequest, Ready,
    Take, WorkReply, WorkRequest,
};
use synapse_link::{Checker, MAX_FRAME_BYTES, PART_BYTES, SERVICE_PATH, STATUS_HEADER};
use synapse_protocol::project::Digests;
use synapse_protocol::POLL_SECS;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tonic::codec::CompressionEncoding;
use tonic::{Code, Status, Streaming};

use crate::auth::{self, Caller, Signed};
use crate::leases::{self, Delivery, HeartbeatQuery, OutputQuery};
use crate::logs::{self, LogQuery};
use crate::{files, tasks, App};

/// An agent opens a new stream long before this.
const STREAM_LIFE: Duration = Duration::from_secs(300);
/// A working agent sends a frame every few seconds.
const SILENCE: Duration = Duration::from_secs(60);
/// How often a stream checks its age, and what no event told it.
const LOOK: Duration = Duration::from_secs(10);
const REPLIES_AHEAD: usize = 64;
const MAX_WATCHED: usize = 4096;
const MAX_TAKES: usize = 1024;

const BAD_FRAME: Denied = (StatusCode::UNAUTHORIZED, "the signature of a frame is not valid");
const BAD_ORDER: Denied = (StatusCode::BAD_REQUEST, "the call has an unexpected frame");
const SILENT: Denied = (StatusCode::REQUEST_TIMEOUT, "the agent was silent for too long");
const TOO_LARGE: Denied = (StatusCode::PAYLOAD_TOO_LARGE, "the request body is too large");
const TOO_MANY: Denied = (StatusCode::TOO_MANY_REQUESTS, "too many requests on one stream");

/// A reply, with the lease of the assignment it carries.
type Reply = (Result<WorkReply, Status>, Option<Delivery>);
type Replies<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>;

/// The bytes of an answer in order.
type Pieces = Box<dyn Iterator<Item = Bytes> + Send>;

fn whole(bytes: Bytes) -> Pieces {
    Box::new(iter::once(bytes))
}

fn refused((status, reason): Denied) -> Status {
    let code = match status {
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => Code::InvalidArgument,
        StatusCode::UNAUTHORIZED => Code::Unauthenticated,
        StatusCode::FORBIDDEN => Code::PermissionDenied,
        StatusCode::NOT_FOUND => Code::NotFound,
        StatusCode::CONFLICT => Code::Aborted,
        StatusCode::PAYLOAD_TOO_LARGE | StatusCode::TOO_MANY_REQUESTS => Code::ResourceExhausted,
        StatusCode::REQUEST_TIMEOUT => Code::DeadlineExceeded,
        StatusCode::SERVICE_UNAVAILABLE => Code::Unavailable,
        _ => Code::Internal,
    };

    let mut refusal = Status::new(code, reason);

    refusal.metadata_mut().insert(STATUS_HEADER, status.as_u16().into());

    refusal
}

fn answer(result: Result<StatusCode, Denied>) -> Answer {
    let (status, reason) = result.map_or_else(|denied| denied, |status| (status, ""));

    Answer {
        status: status.as_u16().into(),
        reason: reason.into(),
    }
}

/// The frames of one call, checked in order.
struct Frames {
    inner: Streaming<Frame>,
    checker: Checker,
}

impl Frames {
    async fn next<T: prost::Message + Default>(&mut self) -> Result<Option<T>, Status> {
        match self.inner.message().await? {
            Some(frame) => self.checker.open(frame).map(Some).ok_or_else(|| refused(BAD_FRAME)),
            None => Ok(None),
        }
    }
}

struct Service(App);

fn caller<T>(request: &tonic::Request<T>) -> Result<(Caller, Checker), Status> {
    let extensions = request.extensions();
    let missing = || Status::internal("the call was not admitted");
    let caller = extensions.get::<Caller>().ok_or_else(missing)?.clone();
    let signed = extensions.get::<Signed>().ok_or_else(missing)?.clone();

    Ok((caller, Checker::new(signed.key, signed.nonce)))
}

fn opened(request: tonic::Request<Streaming<Frame>>) -> Result<(Caller, Frames), Status> {
    let (caller, checker) = caller(&request)?;
    let inner = request.into_inner();

    Ok((caller, Frames { inner, checker }))
}

fn channel<T: Send + 'static>() -> (mpsc::Sender<Result<T, Status>>, Replies<T>) {
    let (send, receive) = mpsc::channel(REPLIES_AHEAD);

    (send, Box::pin(stream::unfold(receive, |mut receive| async { Some((receive.recv().await?, receive)) })))
}

/// One stream that gives tasks to an agent and keeps their leases.
struct Work {
    app: App,
    caller: Caller,
    agent_id: String,
    watched: HashSet<(u64, u64)>,
    takes: JoinSet<(Offer, Option<Delivery>)>,
    losses: watch::Receiver<()>,
    replies: mpsc::Sender<Reply>,
}

async fn offer(app: App, caller: Caller, agent_id: String, take: Take) -> (Offer, Option<Delivery>) {
    let taken = journal::scoped(leases::next(&app, &caller, &agent_id, take.wait_secs.min(POLL_SECS))).await;

    let (answered, taken) = match taken {
        Ok(taken) => (Ok(StatusCode::OK), taken),
        Err(denied) => (Err(auth::still_admitted(&app, &caller).err().unwrap_or(denied)), None),
    };

    let (assignment, delivery) =
        taken.and_then(|(assignment, delivery)| Some((serde_json::to_vec(&assignment).ok()?, delivery))).unzip();

    let offer = Offer {
        number: take.number,
        answer: Some(answer(answered)),
        assignment: assignment.unwrap_or_default().into(),
    };

    (offer, delivery)
}

impl Work {
    async fn reply(&self, kind: work_reply::Kind) {
        self.send(kind, None).await;
    }

    async fn send(&self, kind: work_reply::Kind, delivery: Option<Delivery>) {
        let _ = self.replies.send((Ok(WorkReply { kind: Some(kind) }), delivery)).await;
    }

    async fn tell(&self, (task_id, attempt_id): (u64, u64), result: Result<StatusCode, Denied>) {
        self.reply(work_reply::Kind::Lease(Lease {
            attempt: Some(Attempt {
                task_id,
                attempt_id,
            }),
            answer: Some(answer(result)),
        }))
        .await;
    }

    fn watch(&mut self, attempt: (u64, u64)) {
        if self.watched.len() < MAX_WATCHED {
            self.watched.insert(attempt);
        }
    }

    async fn take(&mut self, take: Take) -> Result<(), Denied> {
        if self.takes.len() >= MAX_TAKES {
            return Err(TOO_MANY);
        }

        if let Err(denied) = self.app.rates.cluster(&self.caller.cluster, true) {
            self.reply(work_reply::Kind::Offer(Offer {
                number: take.number,
                answer: Some(answer(Err(denied))),
                assignment: Bytes::new(),
            }))
            .await;

            return Ok(());
        }

        self.takes.spawn(offer(self.app.clone(), self.caller.clone(), self.agent_id.clone(), take));

        Ok(())
    }

    async fn beat(&mut self, attempt: Attempt) {
        let query = HeartbeatQuery {
            agent_id: self.agent_id.clone(),
            attempt_id: attempt.attempt_id,
        };
        let place = (attempt.task_id, attempt.attempt_id);

        let kept = match self.app.rates.cluster(&self.caller.cluster, true) {
            Ok(()) => {
                let app = State(self.app.clone());

                leases::heartbeat(app, Extension(self.caller.clone()), Path(attempt.task_id), Query(query)).await
            }
            Err(denied) => Err(denied),
        };

        if kept.is_ok() {
            self.watch(place);
        }

        self.tell(place, kept).await;
    }

    /// Tells the agent which of its attempts no longer count.
    async fn look(&mut self) -> Result<(), Denied> {
        auth::still_admitted(&self.app, &self.caller)?;

        let lost: Vec<(u64, u64)> = {
            let slot = self.app.cluster(&self.caller.cluster);
            let store = slot.lock();
            let cluster = store.get(&self.caller.cluster);

            self.watched
                .iter()
                .filter(|(task, attempt)| !cluster.is_some_and(|cluster| cluster.counts(*task, &self.agent_id, *attempt)))
                .copied()
                .collect()
        };

        for place in lost {
            self.watched.remove(&place);
            self.tell(place, Err(NOT_LEASED)).await;
        }

        Ok(())
    }

    async fn run(mut self, mut frames: Frames) -> Result<(), Status> {
        let app = self.app.clone();
        let opened = Instant::now();
        let mut heard = opened;
        let mut look = tokio::time::interval(LOOK);
        let mut here = true;

        loop {
            tokio::select! {
                frame = frames.next::<WorkRequest>() => {
                    heard = Instant::now();

                    match frame?.map(|request| request.kind) {
                        Some(Some(work_request::Kind::Take(take))) => self.take(take).await.map_err(refused)?,
                        Some(Some(work_request::Kind::Beat(attempt))) => self.beat(attempt).await,
                        Some(_) => return Err(refused(BAD_ORDER)),
                        None => return Ok(()),
                    }
                }
                Some(Ok((offer, delivery))) = self.takes.join_next() => self.send(work_reply::Kind::Offer(offer), delivery).await,
                told = self.losses.changed(), if here => {
                    here = told.is_ok();
                    self.look().await.map_err(refused)?;
                }
                _ = look.tick() => {
                    self.look().await.map_err(refused)?;

                    if opened.elapsed() > STREAM_LIFE || (heard.elapsed() > SILENCE && self.takes.is_empty()) {
                        return Err(refused(SILENT));
                    }
                }
                () = self.replies.closed() => return Ok(()),
                () = app.stopped() => break,
            }
        }

        while let Some(taken) = self.takes.join_next().await {
            if let Ok((offer, delivery)) = taken {
                self.send(work_reply::Kind::Offer(offer), delivery).await;
            }
        }

        Ok(())
    }
}

async fn append(app: &App, caller: &Caller, part: LogPart) -> Result<StatusCode, Denied> {
    let attempt = part.attempt.unwrap_or_default();

    let query = LogQuery {
        agent_id: part.agent_id,
        attempt_id: attempt.attempt_id,
        offset: part.offset,
    };

    auth::still_admitted(app, caller)?;
    app.rates.cluster(&caller.cluster, true)?;

    logs::append_log(State(app.clone()), Extension(caller.clone()), Path(attempt.task_id), Query(query), part.data).await
}

async fn receive(frames: &mut Frames, size: u64) -> Result<Bytes, Status> {
    let mut received = Vec::with_capacity(size as usize);

    while let Some(part) = frames.next::<Part>().await? {
        if (received.len() + part.data.len()) as u64 > size {
            return Err(refused(TOO_LARGE));
        }

        received.extend_from_slice(&part.data);
    }

    if received.len() as u64 != size {
        return Err(refused(BAD_ORDER));
    }

    received.shrink_to_fit();

    Ok(received.into())
}

#[tonic::async_trait]
impl Agent for Service {
    type WorkStream = Replies<WorkReply>;
    type LogStream = Replies<Answer>;
    type ReadStream = Replies<Part>;

    async fn work(&self, request: tonic::Request<Streaming<Frame>>) -> Result<tonic::Response<Self::WorkStream>, Status> {
        let app = self.0.clone();
        let (caller, mut frames) = opened(request)?;
        let (replies, answers) = mpsc::channel(REPLIES_AHEAD);

        tokio::spawn(async move {
            let _open = app.metrics.work_streams.enter();
            let refusals = replies.clone();

            let worked = async {
                let first = tokio::time::timeout(SILENCE, frames.next::<WorkRequest>()).await.map_err(|_| refused(SILENT))??;

                let Some(work_request::Kind::Hello(hello)) = first.and_then(|request| request.kind) else {
                    return Err(refused(BAD_ORDER));
                };

                let losses = leases::losses(&app, &caller, &hello.agent_id).map_err(refused)?;

                let running: Vec<(u64, u64)> =
                    hello.running.into_iter().take(MAX_WATCHED).map(|attempt| (attempt.task_id, attempt.attempt_id)).collect();

                if let Some(cluster) = app.cluster(&caller.cluster).lock().get_mut(&caller.cluster) {
                    cluster.compare(&hello.agent_id, &running);
                }

                let work = Work {
                    app,
                    caller,
                    agent_id: hello.agent_id,
                    watched: running.into_iter().collect(),
                    takes: JoinSet::new(),
                    losses,
                    replies,
                };

                work.reply(work_reply::Kind::Ready(Ready {})).await;
                work.run(frames).await
            };

            if let Err(status) = worked.await {
                let _ = refusals.send((Err(status), None)).await;
            }
        });

        Ok(tonic::Response::new(Box::pin(stream::unfold(answers, |mut answers| async {
            let (reply, delivery) = answers.recv().await?;

            if let Some(mut delivery) = delivery {
                delivery.sent();
            }

            Some((reply, answers))
        }))))
    }

    async fn log(&self, request: tonic::Request<Streaming<Frame>>) -> Result<tonic::Response<Self::LogStream>, Status> {
        let app = self.0.clone();
        let (caller, mut frames) = opened(request)?;
        let (replies, answers) = channel();

        tokio::spawn(async move {
            let _open = app.metrics.log_streams.enter();
            let opened = Instant::now();

            while opened.elapsed() < STREAM_LIFE {
                let next = tokio::select! {
                    next = tokio::time::timeout(SILENCE, frames.next::<LogPart>()) => next,
                    () = app.stopped() => return,
                };

                let reply = match next {
                    Ok(Ok(Some(part))) => Ok(answer(append(&app, &caller, part).await)),
                    Ok(Ok(None)) | Err(_) => return,
                    Ok(Err(status)) => Err(status),
                };

                let failed = reply.is_err();

                if replies.send(reply).await.is_err() || failed {
                    return;
                }
            }
        });

        Ok(tonic::Response::new(answers))
    }

    async fn read(&self, request: tonic::Request<Frame>) -> Result<tonic::Response<Self::ReadStream>, Status> {
        let (caller, mut checker) = caller(&request)?;
        let request: ReadRequest = checker.open(request.into_inner()).ok_or_else(|| refused(BAD_FRAME))?;
        let (app, caller) = (State(self.0.clone()), Extension(caller));

        let pieces = match request.kind.ok_or_else(|| refused(BAD_ORDER))? {
            read_request::Kind::Module(sha) => tasks::get_module(app, caller, Path(sha)).await.map(whole),
            read_request::Kind::Input(input) => tasks::get_input(app, caller, Path((input.task_id, input.name))).await.map(whole),
            read_request::Kind::Files(asked) => {
                let digests = Digests { shas: asked.shas };

                files::packed(&app, &caller, &asked.project, &digests).await.map(|(_, packing)| Box::new(packing) as Pieces)
            }
        };

        let parts = pieces.map_err(refused)?.flat_map(|piece| {
            let size = piece.len();

            (0..size).step_by(PART_BYTES).map(move |start| {
                Ok(Part {
                    data: piece.slice(start..size.min(start + PART_BYTES)),
                })
            })
        });

        Ok(tonic::Response::new(Box::pin(stream::iter(parts))))
    }

    async fn write(&self, request: tonic::Request<Streaming<Frame>>) -> Result<tonic::Response<Answer>, Status> {
        let app = &self.0;
        let (caller, mut frames) = opened(request)?;
        let first = tokio::time::timeout(SILENCE, frames.next::<Output>()).await.map_err(|_| refused(SILENT))??;
        let output = first.ok_or_else(|| refused(BAD_ORDER))?;
        let attempt = output.attempt.unwrap_or_default();

        if output.size > app.limits.upload_bytes {
            return Err(refused(TOO_LARGE));
        }

        app.journal.room(auth::waiting_limit(&app.limits), auth::NODE_PATIENCE).await.map_err(refused)?;

        let _reservation = app.uploads.reserve(&app.limits, &caller.cluster, caller.address, output.size).map_err(refused)?;

        let bytes = tokio::time::timeout(auth::read_timeout(output.size), receive(&mut frames, output.size))
            .await
            .map_err(|_| refused(SILENT))??;

        let query = OutputQuery {
            agent_id: Some(output.agent_id),
            attempt_id: Some(attempt.attempt_id),
        };

        let place = Path((attempt.task_id, output.name));
        let written = leases::put_output(State(app.clone()), Extension(caller), place, Query(query), None, bytes).await;

        if written.as_ref().is_err_and(|(status, _)| app.may_repeat(*status)) {
            return Err(Status::unavailable(auth::MOVED.1));
        }

        Ok(tonic::Response::new(answer(written)))
    }
}

/// A proxy that turned a call into HTTP/1.1 would break its streams.
pub fn check_version(version: Version) -> Result<(), Denied> {
    let refusal = (StatusCode::HTTP_VERSION_NOT_SUPPORTED, "gRPC needs HTTP/2 up to this server");

    (version == Version::HTTP_2).then_some(()).ok_or(refusal)
}

/// Admits a call as the HTTP API does.
async fn admit(State(app): State<App>, request: Request, next: Next) -> Response {
    if let Err(denied) = check_version(request.version()) {
        return denied.into_response();
    }

    let (parts, body) = request.into_parts();

    match auth::admit_stream(&app, parts).await {
        Ok(parts) => next.run(Request::from_parts(parts, body)).await,
        Err(denied) => refused(denied).into_http(),
    }
}

pub fn router(app: App) -> Router<App> {
    let service = AgentServer::new(Service(app.clone()))
        .send_compressed(CompressionEncoding::Gzip)
        .max_decoding_message_size(MAX_FRAME_BYTES);

    Router::new()
        .route_service(&format!("{SERVICE_PATH}{{method}}"), service)
        .route_layer(middleware::from_fn_with_state(app, admit))
}
