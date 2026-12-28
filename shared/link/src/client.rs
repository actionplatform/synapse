use std::future::Future;
use std::io::{self, Cursor, Read};
use std::sync::mpsc as threads;
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Result};
use futures_util::{stream, Stream};
use sha2::{Digest, Sha256};
use synapse_protocol::identity::{self, Identity};
use synapse_protocol::{
    cluster, matching_files, rejected, Assignment, Attempt, CONNECT_SECS, POLL_SECS, REPORT_SECS, TRANSFER_SECS,
};
use tokio::runtime::{self, Runtime};
use tokio::sync::{mpsc, Mutex};
use tonic::codec::CompressionEncoding;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};
use tonic::{Request, Status, Streaming};

use crate::logs::Logs;
use crate::wire::agent_client::AgentClient;
use crate::wire::{read_request, Answer, Files, Frame, Input, LogPart, Output, Part, ReadRequest};
use crate::work::{Session, Watch, Watched};
use crate::{Signer, PART_BYTES, SERVICE_PATH, STATUS_HEADER};

/// A proxy may cut a call after a minute, such as Traefik does by default, so no call gets that old.
pub(crate) const STREAM_LIFE: Duration = Duration::from_secs(30);
const PING_LIMIT: Duration = Duration::from_secs(10);
/// A phone pings less often, to save its battery, but before a proxy closes a quiet connection after a minute.
const PING: Duration = Duration::from_secs(if cfg!(target_os = "android") { 45 } else { 10 });
const WINDOW_BYTES: u32 = 4 << 20;
/// The largest answer: an assignment, whose task had to fit in one request.
const MAX_REPLY_BYTES: usize = 16 << 20;

/// What a call failed with. A refusal of the server is a `Rejected`, as over HTTP; anything else is a broken way.
pub(crate) fn failed(status: Status) -> anyhow::Error {
    let code = status.metadata().get(STATUS_HEADER).and_then(|value| value.to_str().ok()?.parse().ok());

    match code {
        Some(code) => rejected(code, status.message()),
        None => anyhow!("gRPC failed: {status}"),
    }
}

pub(crate) fn accepted(answer: Answer) -> Result<()> {
    match answer.status {
        200 => Ok(()),
        status => Err(rejected(u16::try_from(status).unwrap_or(500), &answer.reason)),
    }
}

/// Signs calls as the HTTP API does, and then each of their frames.
pub(crate) struct Caller {
    pub service: AgentClient<Channel>,
    host: String,
    cluster: String,
    identity: Identity,
}

impl Caller {
    fn new(base: &str, token: &str, identity: Identity, ping_while_idle: bool) -> Result<Self> {
        let host = base.split_once("://").map(|(_, rest)| rest).unwrap_or_default().to_string();
        ensure!(!host.is_empty() && !host.contains('/'), "gRPC needs an address without a path");

        let endpoint = Endpoint::from_shared(base.to_string())?
            .connect_timeout(Duration::from_secs(CONNECT_SECS))
            .http2_keep_alive_interval(PING)
            .keep_alive_timeout(PING_LIMIT)
            .keep_alive_while_idle(ping_while_idle)
            .initial_stream_window_size(WINDOW_BYTES)
            .initial_connection_window_size(WINDOW_BYTES);

        let endpoint = match base.starts_with("https://") {
            true => endpoint.tls_config(ClientTlsConfig::new().with_webpki_roots())?,
            false => endpoint,
        };

        Ok(Self {
            service: AgentClient::new(endpoint.connect_lazy())
                .accept_compressed(CompressionEncoding::Gzip)
                .max_decoding_message_size(MAX_REPLY_BYTES),
            host,
            cluster: cluster::id(token),
            identity,
        })
    }

    /// The request of one call and what signs its frames.
    pub fn call<T>(&self, method: &str, body: impl FnOnce(Signer) -> T) -> Result<Request<T>> {
        let nonce = identity::create_nonce();
        let time = identity::now();

        let message = identity::message(&identity::Request {
            host: &self.host,
            cluster: &self.cluster,
            method: "POST",
            target: &format!("{SERVICE_PATH}{method}"),
            time,
            nonce: &nonce,
            digest: &identity::digest(&[]),
        });

        let mut request = Request::new(body(Signer::new(self.identity.clone(), nonce.clone())));
        let metadata = request.metadata_mut();

        metadata.insert(cluster::CLUSTER_HEADER, self.cluster.parse()?);
        metadata.insert(identity::KEY_HEADER, self.identity.public_key().parse()?);
        metadata.insert(identity::TIME_HEADER, time.to_string().parse()?);
        metadata.insert(identity::NONCE_HEADER, nonce.parse()?);
        metadata.insert(identity::SIGNATURE_HEADER, self.identity.sign(&message).parse()?);

        Ok(request)
    }
}

/// The server took too long, which does not tell whether the way is broken.
#[derive(Debug)]
pub struct Late;

impl std::fmt::Display for Late {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "gRPC gave no answer in time")
    }
}

impl std::error::Error for Late {}

async fn limited<T>(limit: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(limit, work).await.map_err(|_| anyhow!(Late))?
}

async fn within<T>(secs: u64, work: impl Future<Output = Result<T>>) -> Result<T> {
    limited(Duration::from_secs(secs), work).await
}

async fn collect(mut parts: Streaming<Part>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();

    while let Some(part) = parts.message().await.map_err(failed)? {
        bytes.extend_from_slice(&part.data);
    }

    Ok(bytes)
}

pub(crate) fn received(frames: mpsc::Receiver<Frame>) -> impl Stream<Item = Frame> {
    stream::unfold(frames, |mut frames| async { Some((frames.recv().await?, frames)) })
}

/// Reads `source` as the call goes on. A read that fails goes to `failure` and ends the call.
fn output_frames(
    output: Output,
    mut source: impl Read,
    failure: threads::Sender<io::Error>,
    mut signer: Signer,
) -> impl Stream<Item = Frame> {
    let first = signer.sign(&output);
    let mut left = output.size;

    let parts = std::iter::from_fn(move || {
        let mut data = vec![0; left.min(PART_BYTES as u64) as usize];

        if data.is_empty() {
            return None;
        }

        if let Err(error) = source.read_exact(&mut data) {
            let _ = failure.send(error);

            return None;
        }

        left -= data.len() as u64;

        Some(signer.sign(&Part { data: data.into() }))
    });

    stream::iter(std::iter::once(first).chain(parts))
}

/// The way of an agent to the server over gRPC, for the threads of an agent.
pub struct Link {
    runtime: Runtime,
    caller: Caller,
    /// Connects only when files move, so that they do not hold the work and its heartbeats.
    files: Caller,
    session: Mutex<Option<Session>>,
    logs: Mutex<Option<Logs>>,
    watched: Watched,
}

impl Link {
    pub fn new(base: &str, token: &str, identity: Identity) -> Result<Self> {
        let runtime = runtime::Builder::new_multi_thread().worker_threads(1).thread_name("grpc").enable_all().build()?;

        let (caller, files) = {
            let _inside = runtime.enter();

            (Caller::new(base, token, identity.clone(), true)?, Caller::new(base, token, identity, false)?)
        };

        Ok(Self {
            runtime,
            caller,
            files,
            session: Mutex::default(),
            logs: Mutex::default(),
            watched: Watched::default(),
        })
    }

    /// Tells `lost` when the server takes an attempt back, until the answer is dropped.
    pub fn watch(&self, task_id: u64, attempt_id: u64, lost: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Watch {
        self.watched.add((task_id, attempt_id), lost)
    }

    async fn session(&self, agent_id: &str) -> Result<Session> {
        let mut current = self.session.lock().await;

        if let Some(session) = current.as_ref().filter(|session| session.serves(agent_id)) {
            return Ok(session.clone());
        }

        *current = None;

        let session = within(CONNECT_SECS + REPORT_SECS, Session::open(&self.caller, agent_id, self.watched.clone())).await?;

        *current = Some(session.clone());

        Ok(session)
    }

    pub fn next(&self, agent_id: &str) -> Result<Option<Assignment>> {
        self.runtime.block_on(async {
            let session = self.session(agent_id).await?;

            within(POLL_SECS + REPORT_SECS, session.take(POLL_SECS)).await
        })
    }

    /// Ends within `limit`, with the time to open the stream.
    pub fn heartbeat(&self, task_id: u64, agent_id: &str, attempt_id: u64, limit: Duration) -> Result<()> {
        self.runtime.block_on(limited(limit, async { self.session(agent_id).await?.beat(task_id, attempt_id).await }))
    }

    async fn read(&self, kind: read_request::Kind) -> Result<Vec<u8>> {
        let request = self.files.call("Read", |mut signer| signer.sign(&ReadRequest { kind: Some(kind) }))?;
        let answer = self.files.service.clone().read(request).await.map_err(failed)?;

        collect(answer.into_inner()).await
    }

    fn fetch(&self, kind: read_request::Kind) -> Result<Vec<u8>> {
        self.runtime.block_on(within(TRANSFER_SECS, self.read(kind)))
    }

    pub fn get_module(&self, sha: &str) -> Result<Vec<u8>> {
        let bytes = self.fetch(read_request::Kind::Module(sha.into()))?;

        if hex::encode(Sha256::digest(&bytes)) != sha {
            bail!("the module does not match its digest");
        }

        Ok(bytes)
    }

    pub fn get_input(&self, task_id: u64, name: &str) -> Result<Vec<u8>> {
        self.fetch(read_request::Kind::Input(Input {
            task_id,
            name: name.into(),
        }))
    }

    pub fn read_files(&self, project: &str, shas: &[String]) -> Result<Vec<Vec<u8>>> {
        let packed = self.fetch(read_request::Kind::Files(Files {
            project: project.into(),
            shas: shas.to_vec(),
        }))?;

        matching_files(&packed, shas)
    }

    pub fn put_output(&self, task_id: u64, attempt: &Attempt, name: &str, bytes: Vec<u8>) -> Result<()> {
        self.send_output(task_id, attempt, name, bytes.len() as u64, Cursor::new(bytes))
    }

    /// Sends the `size` bytes of `source` without holding all of them.
    pub fn send_output(
        &self,
        task_id: u64,
        attempt: &Attempt,
        name: &str,
        size: u64,
        source: impl Read + Send + 'static,
    ) -> Result<()> {
        let output = Output {
            agent_id: attempt.agent_id.clone(),
            attempt: Some(crate::wire::Attempt {
                task_id,
                attempt_id: attempt.id,
            }),
            name: name.into(),
            size,
        };

        self.runtime.block_on(within(TRANSFER_SECS, async {
            let (failure, failures) = threads::channel();
            let request = self.files.call("Write", |signer| output_frames(output, source, failure, signer))?;
            let answer = self.files.service.clone().write(request).await;

            if let Ok(error) = failures.try_recv() {
                return Err(error.into());
            }

            accepted(answer.map_err(failed)?.into_inner())
        }))
    }

    async fn logs(&self) -> Result<Logs> {
        let mut current = self.logs.lock().await;

        if let Some(logs) = current.as_ref().filter(|logs| logs.open_for_more()) {
            return Ok(logs.clone());
        }

        *current = None;

        let logs = Logs::open(&self.caller).await?;

        *current = Some(logs.clone());

        Ok(logs)
    }

    /// The parts of every log share one call. A caller sends the next part of a log after the answer to the last one.
    pub fn append_log(&self, task_id: u64, agent_id: &str, attempt_id: u64, offset: u64, bytes: Vec<u8>) -> Result<()> {
        let part = LogPart {
            agent_id: agent_id.into(),
            attempt: Some(crate::wire::Attempt {
                task_id,
                attempt_id,
            }),
            offset,
            data: bytes.into(),
        };

        self.runtime.block_on(async {
            let logs = within(REPORT_SECS, self.logs()).await?;

            match within(REPORT_SECS, logs.send(&part)).await {
                Ok(answer) => accepted(answer),
                Err(error) => {
                    self.logs.lock().await.take_if(|current| current.is(&logs));

                    Err(error)
                }
            }
        })
    }
}
