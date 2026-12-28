pub mod application;
pub mod cluster;
pub mod identity;
mod node_limits;
pub mod project;
pub mod tools;
pub mod translation;
mod variables;
pub mod workflow;

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use flate2::write::GzEncoder;
use flate2::Compression;
use rand_core::{OsRng, RngCore};
use reqwest::blocking::Request;
use reqwest::blocking::{Client as Http, RequestBuilder, Response};
use reqwest::header::{HeaderValue, ACCEPT_ENCODING, CONTENT_ENCODING};
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use application::{ApplicationInfo, CreatedApplication, NewApplication, Rules};
use identity::Identity;
pub use node_limits::{Hours, NodeLimits};
use project::{Digests, Missing, Project, ProjectResponse};
use tools::{InstallOrder, InstallReport, NewInstall, Tool};
use translation::{NewTranslation, TranslationInfo};
pub use variables::Variables;
use workflow::{NewWorkflow, NewWorkflowResponse, WorkflowInfo, WorkflowSummary};

/// The version of what agents and server say to each other. Raise it with every incompatible change.
pub const PROTOCOL_VERSION: u32 = 1;
pub const LEASE_SECS: u64 = 30;
pub const GRACE_SECS: u64 = 30;
pub const HEARTBEAT_SECS: u64 = 10;
pub const POLL_SECS: u64 = 25;
pub const USAGE_SECS: u64 = 5;
/// How often a node reports while it runs nothing and little changes.
pub const IDLE_USAGE_SECS: u64 = 15;
pub const LOG_TAIL_BYTES: usize = 64 << 10;
/// The feature of a server that also speaks gRPC, on the same port.
pub const GRPC_FEATURE: &str = "grpc";
pub const NODE_REVOKED: &str = "this node was revoked";
pub const NODE_REPLACED: &str = "this device joined the cluster again, and this agent was replaced";
/// Shells a command may ask for. Without one the agent uses `sh`.
pub const SHELLS: [&str; 2] = ["sh", "cmd"];
/// The most retries a task may ask for.
pub const MAX_RETRIES: u32 = 10;
const MAX_CPUS: f64 = 4096.0;
/// The taint, and the label to avoid, that count only while the machine runs on its battery.
pub const ON_BATTERY: &str = "on-battery";
/// Before the name of a node, a label that only that node has.
pub const NODE_PREFIX: &str = "node:";
pub const TRANSFER_SECS: u64 = 900;
const BUSY_RETRIES: u64 = 5;
const COMPRESS_FROM: usize = 4 << 10;
/// The time of a small report, which must end well before the lease does.
pub const REPORT_SECS: u64 = 10;
pub const CONNECT_SECS: u64 = 10;
/// A connection that stays silent this long is dead, such as after the machine changed networks.
#[cfg(any(target_os = "android", target_os = "linux"))]
const DEAD_SECS: u64 = 20;

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// A random time between half of `delay` and one and a half, so that clients that failed together do not come back together.
pub fn spread(delay: Duration) -> Duration {
    delay.mul_f64(0.5 + f64::from(OsRng.next_u32()) / f64::from(u32::MAX))
}

/// Reads a number of CPUs, such as 0.5 or 2, as thousandths.
pub fn cpu_millis(cpus: f64) -> Result<u64> {
    if !(0.0..=MAX_CPUS).contains(&cpus) {
        bail!("bad number of CPUs {cpus}, use one such as 0.5 or 2");
    }

    Ok((cpus * 1000.0).round() as u64)
}

/// Why a server refuses an agent. It accepts its own version of the protocol and the one before.
pub fn incompatible(agent: u32) -> Option<&'static str> {
    refusal(agent, PROTOCOL_VERSION)
}

fn refusal(agent: u32, server: u32) -> Option<&'static str> {
    if agent > server {
        return Some("this agent speaks a newer protocol than the server, update the server");
    }

    if server - agent > 1 {
        return Some("this agent speaks a protocol that the server no longer accepts, update the agent");
    }

    None
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct RegisterRequest {
    /// Zero when the agent is older than the versions of the protocol.
    #[serde(default)]
    pub protocol: u32,
    pub name: String,
    pub os: String,
    pub arch: String,
    pub cpus: usize,
    pub memory_mb: u64,
    #[serde(default)]
    pub shell: bool,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Reasons to refuse a task. Only tasks that tolerate all of them run on the node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_battery: Option<bool>,
    /// What the agent can do beyond the first version of the protocol.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// Refuses commands that do not run in a container.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub containers_only: bool,
    /// The machine, as `identity::device` hides it. One device is one node, whatever its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The tools of the machine that a task can require.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    /// Whether the machine lets the owner of the cluster install tools on it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote_install: bool,
}

/// What a node has that changed after it registered. It takes the place of all it had.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct NodeLabels {
    pub labels: Vec<String>,
    #[serde(default)]
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub remote_install: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RegisterResponse {
    pub agent_id: String,
    #[serde(default, skip_serializing_if = "NodeLimits::is_empty")]
    pub limits: NodeLimits,
    /// What the server can do beyond the first version of the protocol.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// The largest file that the server accepts. An earlier version tells none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_upload_bytes: Option<u64>,
}

/// Answers a report of usage, so a change of the limits reaches a running agent.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct UsageResponse {
    #[serde(default, skip_serializing_if = "NodeLimits::is_empty")]
    pub limits: NodeLimits,
    /// What the owner of the cluster asked the node to install and it did not start yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<InstallOrder>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct LimitsSpec {
    pub memory_mb: u64,
    pub fuel: u64,
    pub timeout_secs: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct NewTask {
    pub job_id: String,
    pub module_sha: String,
    pub args: Vec<String>,
    pub input_names: Vec<String>,
    pub limits: LimitsSpec,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub runs_on: Vec<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(default)]
    pub env: Variables,
    /// Queues the task even when no node of the cluster can run it yet.
    #[serde(default)]
    pub wait_for_node: bool,
    /// Runs the task on more nodes until two of them return the same result.
    #[serde(default)]
    pub validate: bool,
    /// Attempts after the first one. Without it a module gets 2 and a command none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    /// Thousandths of a CPU reserved on the node while the task runs.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cpu_millis: u64,
    /// Free disk the node must have when the task starts. Running tasks keep what they asked for.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub disk_mb: u64,
    /// Labels the node must not have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<String>,
    /// Taints of a node that do not matter to the task.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tolerates: Vec<String>,
    /// The digest of the project the command starts in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Patterns of the files the command leaves for the client, such as `dist/*.whl`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    /// Returns the changes the command made to the project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub patch: bool,
    /// Names a folder of the machine that stays between tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<String>,
    /// Names the request, so that sending it again does not run it twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_key: Option<String>,
    /// Tools the node must have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    /// The application that sent the task. The server fills it in, whatever the client says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NewTaskResponse {
    pub task_id: u64,
    /// The request was sent before with the same key, and nothing new was created.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeated: bool,
    /// Bytes left in the storage of the cluster, only when it is almost full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_left_bytes: Option<u64>,
}

/// What the deletion of the files of finished work gave back to the cluster.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FreedStorage {
    pub freed_bytes: u64,
}

/// Many tasks of one job, created together or not at all.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct NewJob {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_key: Option<String>,
    pub tasks: Vec<NewTask>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NewJobResponse {
    /// The tasks in the order they were sent.
    pub task_ids: Vec<u64>,
    /// The request was sent before with the same key, and nothing new was created.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeated: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ModuleResponse {
    pub sha: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Assignment {
    pub task_id: u64,
    pub attempt_id: u64,
    pub module_sha: String,
    pub args: Vec<String>,
    pub input_names: Vec<String>,
    pub limits: LimitsSpec,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    /// The digest of the project the command starts in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Patterns of the files the command leaves for the client, such as `dist/*.whl`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    /// Returns the changes the command made to the project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub patch: bool,
    /// Names a folder of the machine that stays between tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<String>,
    /// Thousandths of a CPU that the command may not exceed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cpu_millis: Option<u64>,
}

/// One run of a task by one agent.
#[derive(Debug, Clone)]
pub struct Attempt {
    pub agent_id: String,
    pub id: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Completion {
    pub agent_id: String,
    pub attempt_id: u64,
    pub outcome: String,
    pub completed: bool,
    pub fuel_used: u64,
    pub elapsed_ms: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NodeInfo {
    pub agent_id: String,
    pub name: String,
    pub os: String,
    pub arch: String,
    pub cpus: usize,
    pub memory_mb: u64,
    pub state: String,
    pub running: usize,
    pub completed: u64,
    pub last_seen_secs: u64,
    #[serde(default)]
    pub shell: bool,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_battery: Option<bool>,
    /// Refuses commands that do not run in a container.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub containers_only: bool,
    /// Takes no new task until it is resumed.
    #[serde(default)]
    pub drained: bool,
    /// Absent from a server of an earlier version.
    #[serde(default)]
    pub limits: NodeLimits,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub reputation: Vec<Reputation>,
    /// Absent when the node sent nothing lately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Sample>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub remote_install: bool,
    /// The tools the node lacks and can install now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installable: Vec<String>,
    /// The installations asked of the node, the newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installs: Vec<tools::Install>,
}

/// What a node measures on its machine.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Usage {
    /// Absent when the machine cannot tell, as on Android.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f32>,
    pub memory_used_mb: u64,
    pub memory_total_mb: u64,
    #[serde(default)]
    pub disk_free_mb: Option<u64>,
    #[serde(default)]
    pub disk_total_mb: Option<u64>,
    /// Tasks the node runs at once.
    #[serde(default)]
    pub slots: usize,
    /// Absent when the machine cannot tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_battery: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f32>,
    pub memory_used_mb: u64,
}

/// What validation found about the results of a node for one module.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Reputation {
    pub module_sha: String,
    /// Results confirmed in a row. One wrong result sets it back to zero.
    pub valid: u64,
    /// Wrong results since the module was sent.
    pub invalid: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TaskInfo {
    pub task_id: u64,
    pub status: String,
    pub attempts: u32,
    pub agent: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub outcome: Option<String>,
    pub outputs: Vec<String>,
    #[serde(default)]
    pub log: bool,
    /// The task failed too often. It keeps its inputs and runs again only when released.
    #[serde(default)]
    pub quarantined: bool,
    /// Seconds until the next attempt, while the task waits after a failure.
    #[serde(default)]
    pub retry_in_secs: Option<u64>,
    /// Results received from different nodes, when the task is validated.
    #[serde(default)]
    pub results: usize,
    /// Two nodes returned the same result.
    #[serde(default)]
    pub validated: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TaskEvent {
    pub at_ms: u64,
    /// `queued`, `started`, `failed`, `lost`, `released`, `cancelled` or `finished`.
    pub kind: String,
    pub node: Option<String>,
    pub detail: Option<String>,
}

/// What one node is missing to run a pending task. Nothing means it can take it.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NodeLacks {
    pub node: String,
    pub lacks: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TaskDetail {
    #[serde(flatten)]
    pub task: TaskInfo,
    pub events: Vec<TaskEvent>,
    pub nodes: Vec<NodeLacks>,
    /// Why the task waits although a node could run it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct JobInfo {
    pub job_id: String,
    pub total: usize,
    pub staging: usize,
    pub pending: usize,
    pub running: usize,
    pub done: usize,
    pub failed: usize,
    pub tasks: Vec<TaskInfo>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Credentials {
    pub email: String,
    pub password: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SessionInfo {
    pub token: String,
    pub expires_secs: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ClusterInfo {
    pub id: String,
    #[serde(default)]
    pub email: Option<String>,
    pub join_token: String,
    pub nodes: usize,
    pub max_nodes: usize,
    pub storage_bytes: u64,
    pub max_storage_bytes: u64,
    pub max_upload_bytes: u64,
    pub retention_secs: u64,
    /// The application that asks, with its limits and its use of today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<ApplicationInfo>,
}

#[derive(Debug)]
pub struct Rejected {
    pub status: StatusCode,
    pub reason: String,
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "server answered {}", self.status)?;

        if !self.reason.is_empty() {
            write!(f, ": {}", self.reason)?;
        }

        Ok(())
    }
}

impl std::error::Error for Rejected {}

fn answered(error: &anyhow::Error, status: StatusCode, reason: &str) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|rejected| rejected.status == status && rejected.reason == reason)
}

/// Whether the server answered that the key of this node was revoked.
pub fn revoked(error: &anyhow::Error) -> bool {
    answered(error, StatusCode::UNAUTHORIZED, NODE_REVOKED)
}

/// Whether the server answered that another agent of this device took the place of this one.
pub fn replaced(error: &anyhow::Error) -> bool {
    answered(error, StatusCode::CONFLICT, NODE_REPLACED)
}

/// The error of a refusal that did not come over the HTTP API.
/// Asks a server whether it is ready.
pub fn ready(server: &str) -> Result<()> {
    let http = Http::builder().timeout(Duration::from_secs(REPORT_SECS)).build()?;

    accepted(http.get(format!("{}/ready", server.trim_end_matches('/'))).send()?)?;

    Ok(())
}

pub fn rejected(status: u16, reason: &str) -> anyhow::Error {
    anyhow!(Rejected {
        status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        reason: reason.into(),
    })
}

/// Splits packed files, which must be the ones with these digests.
pub fn matching_files(packed: &[u8], shas: &[String]) -> Result<Vec<Vec<u8>>> {
    let files = project::unpack(packed)?;

    if files.len() != shas.len() || files.iter().zip(shas).any(|(file, sha)| hex::encode(Sha256::digest(file)) != *sha) {
        bail!("a file of the project does not match its digest");
    }

    Ok(files.into_iter().map(<[u8]>::to_vec).collect())
}

fn accepted(response: Response) -> Result<Response> {
    let status = response.status();

    if status.is_success() {
        return Ok(response);
    }

    let reason = response.text().unwrap_or_default().trim().to_string();

    Err(anyhow!(Rejected { status, reason }))
}

/// Compresses a large body, unless it hardly gets smaller.
fn compress(request: &mut Request) -> Result<()> {
    let Some(body) = request.body().and_then(|body| body.as_bytes()).filter(|body| body.len() >= COMPRESS_FROM) else {
        return Ok(());
    };

    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(4));
    encoder.write_all(body)?;

    let packed = encoder.finish()?;

    if packed.len() >= body.len() / 10 * 9 {
        return Ok(());
    }

    *request.body_mut() = Some(packed.into());
    request.headers_mut().insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));

    Ok(())
}

pub struct Client {
    base: String,
    token: String,
    /// What names the cluster of the token to the server.
    cluster: String,
    identity: Option<Identity>,
    http: Http,
    /// The server said it takes compressed bodies. An earlier one never says so.
    gzip: AtomicBool,
}

impl Client {
    pub fn new(base: &str, token: &str) -> Result<Self> {
        let http = Http::builder()
            .timeout(Duration::from_secs(POLL_SECS + 35))
            .connect_timeout(Duration::from_secs(CONNECT_SECS))
            .tcp_keepalive(Duration::from_secs(10))
            .tcp_keepalive_interval(Duration::from_secs(5))
            .tcp_keepalive_retries(2);

        #[cfg(any(target_os = "android", target_os = "linux"))]
        let http = http.tcp_user_timeout(Duration::from_secs(DEAD_SECS));

        let http = http.build()?;

        Ok(Self {
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
            cluster: cluster::id(token),
            identity: None,
            http,
            gzip: AtomicBool::new(false),
        })
    }

    pub fn with_identity(mut self, identity: Identity) -> Self {
        self.identity = Some(identity);
        self
    }

    pub fn identity(&self) -> Option<Identity> {
        self.identity.clone()
    }

    fn signed(&self, identity: &Identity, mut request: Request) -> Result<Response> {
        let time = identity::now();
        let url = request.url();

        let target = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_string(),
        };

        let host = match (url.host_str().unwrap_or_default(), url.port()) {
            (host, Some(port)) => format!("{host}:{port}"),
            (host, None) => host.to_string(),
        };

        let nonce = identity::create_nonce();

        let message = identity::message(&identity::Request {
            host: &host,
            cluster: &self.cluster,
            method: request.method().as_str(),
            target: &target,
            time,
            nonce: &nonce,
            digest: &identity::digest(request.body().and_then(|body| body.as_bytes()).unwrap_or_default()),
        });

        let registering = url.path().ends_with("/v1/agents/register");
        let headers = request.headers_mut();

        headers.insert(cluster::CLUSTER_HEADER, self.cluster.parse()?);
        headers.insert(identity::KEY_HEADER, identity.public_key().parse()?);
        headers.insert(identity::TIME_HEADER, time.to_string().parse()?);
        headers.insert(identity::NONCE_HEADER, nonce.parse()?);
        headers.insert(identity::SIGNATURE_HEADER, identity.sign(&message).parse()?);

        if registering {
            headers.insert(identity::JOIN_HEADER, self.token.parse()?);
        }

        Ok(self.http.execute(request)?)
    }

    pub fn drain(&self, key: &str) -> Result<()> {
        self.send(self.http.post(self.address(&["nodes", key, "drain"])?))?;

        Ok(())
    }

    pub fn resume(&self, key: &str) -> Result<()> {
        self.send(self.http.post(self.address(&["nodes", key, "resume"])?))?;

        Ok(())
    }

    /// Replaces all the limits of a node.
    pub fn limit(&self, key: &str, limits: &NodeLimits) -> Result<()> {
        self.send(self.http.put(self.address(&["nodes", key, "limits"])?).json(limits))?;

        Ok(())
    }

    pub fn revoke(&self, key: &str) -> Result<()> {
        self.send(self.http.post(self.address(&["nodes", key, "revoke"])?))?;

        Ok(())
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    /// The address of a path whose parts may hold any character.
    fn address(&self, parts: &[&str]) -> Result<Url> {
        let mut url = Url::parse(&self.base)?;

        url.path_segments_mut()
            .map_err(|()| anyhow!("{} is not the address of a server", self.base))?
            .pop_if_empty()
            .push("v1")
            .extend(parts);

        Ok(url)
    }

    fn file(&self, task_id: u64, direction: &str, name: &str) -> Result<Url> {
        self.address(&["tasks", &task_id.to_string(), direction, name])
    }

    fn transfer(&self, request: RequestBuilder) -> Result<Response> {
        self.send(request.timeout(Duration::from_secs(TRANSFER_SECS)))
    }

    fn send(&self, request: RequestBuilder) -> Result<Response> {
        self.send_until(request, None)
    }

    /// Repeats a request that a busy server refused. With a deadline, all the attempts end before it.
    fn send_until(&self, request: RequestBuilder, deadline: Option<Instant>) -> Result<Response> {
        let limited = |request: RequestBuilder| match deadline {
            Some(deadline) => request.timeout(deadline.saturating_duration_since(Instant::now())),
            None => request,
        };

        for attempt in 1..=BUSY_RETRIES {
            let Some(copy) = request.try_clone() else {
                break;
            };

            let response = self.attempt(limited(copy))?;

            if response.status() != StatusCode::SERVICE_UNAVAILABLE {
                return accepted(response);
            }

            let pause = spread(Duration::from_secs(attempt));

            if deadline.is_some_and(|deadline| Instant::now() + pause >= deadline) {
                return accepted(response);
            }

            thread::sleep(pause);
        }

        accepted(self.attempt(limited(request))?)
    }

    fn attempt(&self, request: RequestBuilder) -> Result<Response> {
        let response = match &self.identity {
            Some(identity) => {
                let mut request = request.build()?;

                if self.gzip.load(Ordering::Relaxed) {
                    compress(&mut request)?;
                }

                self.signed(identity, request)?
            }
            None => {
                let mut request = request.bearer_auth(&self.token).build()?;

                if self.gzip.load(Ordering::Relaxed) {
                    compress(&mut request)?;
                }

                self.http.execute(request)?
            }
        };

        if response.headers().get(ACCEPT_ENCODING).is_some_and(|value| value.as_bytes() == b"gzip") {
            self.gzip.store(true, Ordering::Relaxed);
        }

        Ok(response)
    }

    /// Creates the cluster of the admin token of this client. Repeating it with the same email and password changes nothing.
    pub fn create_cluster(&self, owner: &Credentials) -> Result<ClusterInfo> {
        Ok(self.send(self.http.post(self.url("/v1/cluster")).json(owner))?.json()?)
    }

    pub fn sign_in(&self, owner: &Credentials) -> Result<SessionInfo> {
        Ok(self.send(self.http.post(self.url("/v1/sessions")).json(owner))?.json()?)
    }

    pub fn sign_out(&self) -> Result<()> {
        self.send(self.http.post(self.url("/v1/sessions/end")))?;

        Ok(())
    }

    /// Sets the password of an owner with the key that the server keeps on its own machine.
    pub fn reset_password(&self, key: &str, owner: &Credentials) -> Result<()> {
        let request = self.http.post(self.url("/v1/password/local")).header(cluster::LOCAL_HEADER, key);

        self.send(request.json(owner))?;

        Ok(())
    }

    pub fn cluster(&self) -> Result<ClusterInfo> {
        Ok(self.send(self.http.get(self.url("/v1/cluster")))?.json()?)
    }

    /// Creates the key of an application, which is shown only now.
    pub fn create_application(&self, application: &NewApplication) -> Result<CreatedApplication> {
        Ok(self.send(self.http.post(self.url("/v1/applications")).json(application))?.json()?)
    }

    pub fn applications(&self) -> Result<Vec<ApplicationInfo>> {
        Ok(self.send(self.http.get(self.url("/v1/applications")))?.json()?)
    }

    pub fn set_rules(&self, name: &str, rules: &Rules) -> Result<ApplicationInfo> {
        Ok(self.send(self.http.post(self.address(&["applications", name, "rules"])?).json(rules))?.json()?)
    }

    /// Ends the key of an application and stops its work.
    pub fn revoke_application(&self, name: &str) -> Result<()> {
        self.send(self.http.post(self.address(&["applications", name, "revoke"])?))?;

        Ok(())
    }

    pub fn register(&self, request: &RegisterRequest) -> Result<RegisterResponse> {
        let response = self.send(self.http.post(self.url("/v1/agents/register")).json(request))?;
        Ok(response.json()?)
    }

    pub fn nodes(&self) -> Result<Vec<NodeInfo>> {
        Ok(self.send(self.http.get(self.url("/v1/nodes")))?.json()?)
    }

    /// The nodes without their history, which grows the answer. A server of an earlier version sends it all the same.
    pub fn nodes_without_history(&self) -> Result<Vec<NodeInfo>> {
        let mut url = self.address(&["nodes"])?;

        url.query_pairs_mut().append_pair("history", "false");

        Ok(self.send(self.http.get(url))?.json()?)
    }

    /// The digest of a module, which is sent only when the server does not have it.
    pub fn keep_module(&self, bytes: &[u8]) -> Result<String> {
        let sha = hex::encode(Sha256::digest(bytes));

        match self.send(self.http.head(self.url(&format!("/v1/modules/{sha}")))) {
            Ok(_) => Ok(sha),
            Err(error) if error.is::<Rejected>() => Ok(self.put_module(bytes.to_vec())?.sha),
            Err(error) => Err(error),
        }
    }

    pub fn put_module(&self, bytes: Vec<u8>) -> Result<ModuleResponse> {
        Ok(self.transfer(self.http.put(self.url("/v1/modules")).body(bytes))?.json()?)
    }

    pub fn get_module(&self, sha: &str) -> Result<Vec<u8>> {
        let bytes: Vec<u8> = self.transfer(self.http.get(self.url(&format!("/v1/modules/{sha}"))))?.bytes()?.into();

        if hex::encode(Sha256::digest(&bytes)) != sha {
            bail!("the module does not match its digest");
        }

        Ok(bytes)
    }

    /// The files among `shas` that the server does not have.
    pub fn missing_files(&self, shas: &[String]) -> Result<Vec<String>> {
        let request = self.http.post(self.url("/v1/files/missing")).json(&Digests {
            shas: shas.to_vec(),
        });
        let answer: Missing = self.send(request)?.json()?;

        Ok(answer.missing)
    }

    /// Sends many files at once and answers their digests, in order.
    pub fn put_files<T: AsRef<[u8]>>(&self, files: &[T]) -> Result<Vec<String>> {
        let answer: Digests = self.transfer(self.http.put(self.url("/v1/files")).body(project::pack(files)))?.json()?;

        Ok(answer.shas)
    }

    /// Keeps a folder whose files were sent before, and answers the digest that a task names.
    pub fn put_project(&self, project: &Project) -> Result<String> {
        let answer: ProjectResponse = self.transfer(self.http.put(self.url("/v1/projects")).json(project))?.json()?;

        Ok(answer.project)
    }

    /// Reads many files at once. Each one is checked against its digest.
    pub fn read_files(&self, project: &str, shas: &[String]) -> Result<Vec<Vec<u8>>> {
        let request = self.http.post(self.address(&["projects", project, "files"])?).json(&Digests {
            shas: shas.to_vec(),
        });

        matching_files(&self.transfer(request)?.bytes()?, shas)
    }

    pub fn create_task(&self, task: &NewTask) -> Result<NewTaskResponse> {
        Ok(self.send(self.http.post(self.url("/v1/tasks")).json(task))?.json()?)
    }

    /// Creates many tasks of one job. Those without inputs are queued at once.
    pub fn create_job(&self, job: &NewJob) -> Result<NewJobResponse> {
        Ok(self.send(self.http.post(self.url("/v1/jobs")).json(job))?.json()?)
    }

    pub fn put_input(&self, task_id: u64, name: &str, bytes: Vec<u8>) -> Result<()> {
        self.transfer(self.http.put(self.file(task_id, "inputs", name)?).body(bytes))?;

        Ok(())
    }

    pub fn ready(&self, task_id: u64) -> Result<()> {
        self.send(self.http.post(self.url(&format!("/v1/tasks/{task_id}/ready"))))?;
        Ok(())
    }

    pub fn release(&self, task_id: u64) -> Result<()> {
        self.send(self.http.post(self.url(&format!("/v1/tasks/{task_id}/release"))))?;
        Ok(())
    }

    pub fn next(&self, agent_id: &str) -> Result<Option<Assignment>> {
        let url = self.url(&format!("/v1/tasks/next?agent_id={agent_id}&wait={POLL_SECS}"));
        let response = self.send(self.http.get(url).timeout(Duration::from_secs(POLL_SECS + 10)))?;

        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }

        Ok(Some(response.json()?))
    }

    pub fn get_input(&self, task_id: u64, name: &str) -> Result<Vec<u8>> {
        Ok(self.transfer(self.http.get(self.file(task_id, "inputs", name)?))?.bytes()?.into())
    }

    /// Ends within `limit`, whatever the server does.
    pub fn heartbeat(&self, task_id: u64, agent_id: &str, attempt_id: u64, limit: Duration) -> Result<()> {
        let deadline = Instant::now() + limit;
        let url = self.url(&format!("/v1/tasks/{task_id}/heartbeat?agent_id={agent_id}&attempt_id={attempt_id}"));

        self.send_until(self.http.post(url), Some(deadline))?;

        Ok(())
    }

    /// Answers the limits of the node. A server of an earlier version answers none.
    pub fn report_usage(&self, agent_id: &str, usage: &Usage) -> Result<UsageResponse> {
        let url = self.url(&format!("/v1/agents/usage?agent_id={agent_id}"));
        let response = self.send(self.http.post(url).json(usage).timeout(Duration::from_secs(REPORT_SECS)))?;

        Ok(response.json().unwrap_or_default())
    }

    pub fn set_labels(&self, agent_id: &str, labels: &NodeLabels) -> Result<()> {
        let url = self.url(&format!("/v1/agents/labels?agent_id={agent_id}"));

        self.send(self.http.post(url).json(labels).timeout(Duration::from_secs(REPORT_SECS)))?;

        Ok(())
    }

    pub fn report_install(&self, agent_id: &str, report: &InstallReport) -> Result<()> {
        let url = self.url(&format!("/v1/agents/install?agent_id={agent_id}"));

        self.send(self.http.post(url).json(report).timeout(Duration::from_secs(REPORT_SECS)))?;

        Ok(())
    }

    /// Asks a node to install a tool of the catalog. Only the owner of the cluster may.
    pub fn install(&self, key: &str, tool: &str) -> Result<()> {
        let url = self.url(&format!("/v1/nodes/{key}/install"));
        let body = NewInstall { tool: tool.into() };

        self.send(self.http.post(url).json(&body).timeout(Duration::from_secs(REPORT_SECS)))?;

        Ok(())
    }

    /// Takes the node out of the cluster. Its tasks go to other nodes.
    pub fn leave(&self, agent_id: &str) -> Result<()> {
        let url = self.url(&format!("/v1/agents/leave?agent_id={agent_id}"));

        self.send(self.http.post(url).timeout(Duration::from_secs(REPORT_SECS)))?;

        Ok(())
    }

    /// Tells that the node takes no task for now, or that its pause ended.
    pub fn report_pause(&self, agent_id: &str, paused: bool) -> Result<()> {
        let url = self.url(&format!("/v1/agents/pause?agent_id={agent_id}&paused={paused}"));

        self.send(self.http.post(url).timeout(Duration::from_secs(REPORT_SECS)))?;

        Ok(())
    }

    pub fn append_log(&self, task_id: u64, agent_id: &str, attempt_id: u64, offset: u64, bytes: Vec<u8>) -> Result<()> {
        let url = self.url(&format!("/v1/tasks/{task_id}/log?agent_id={agent_id}&attempt_id={attempt_id}&offset={offset}"));

        self.send(self.http.post(url).body(bytes).timeout(Duration::from_secs(REPORT_SECS)))?;

        Ok(())
    }

    pub fn get_log(&self, task_id: u64) -> Result<Vec<u8>> {
        Ok(self.transfer(self.http.get(self.url(&format!("/v1/tasks/{task_id}/log"))))?.bytes()?.into())
    }

    /// With an attempt, the server refuses the output once the task went on to another one.
    pub fn put_output(&self, task_id: u64, attempt: Option<&Attempt>, name: &str, bytes: Vec<u8>) -> Result<()> {
        let mut url = self.file(task_id, "outputs", name)?;

        if let Some(attempt) = attempt {
            url.query_pairs_mut().append_pair("agent_id", &attempt.agent_id).append_pair("attempt_id", &attempt.id.to_string());
        }

        self.transfer(self.http.put(url).body(bytes))?;

        Ok(())
    }

    pub fn complete(&self, task_id: u64, completion: &Completion) -> Result<()> {
        self.send(self.http.post(self.url(&format!("/v1/tasks/{task_id}/complete"))).json(completion))?;
        Ok(())
    }

    pub fn get_output(&self, task_id: u64, name: &str) -> Result<Vec<u8>> {
        Ok(self.transfer(self.http.get(self.file(task_id, "outputs", name)?))?.bytes()?.into())
    }

    pub fn create_workflow(&self, workflow: &NewWorkflow) -> Result<NewWorkflowResponse> {
        Ok(self.send(self.http.post(self.url("/v1/workflows")).json(workflow))?.json()?)
    }

    /// Reads a pipeline file on the server. Nothing runs.
    pub fn translate_workflow(&self, translation: &NewTranslation) -> Result<TranslationInfo> {
        Ok(self.send(self.http.post(self.url("/v1/workflows/translate")).json(translation))?.json()?)
    }

    pub fn workflows(&self) -> Result<Vec<WorkflowSummary>> {
        Ok(self.send(self.http.get(self.url("/v1/workflows")))?.json()?)
    }

    pub fn workflow(&self, id: &str) -> Result<WorkflowInfo> {
        Ok(self.send(self.http.get(self.address(&["workflows", id])?))?.json()?)
    }

    pub fn cancel_workflow(&self, id: &str) -> Result<()> {
        self.send(self.http.post(self.address(&["workflows", id, "cancel"])?))?;

        Ok(())
    }

    pub fn task(&self, task_id: u64) -> Result<TaskDetail> {
        Ok(self.send(self.http.get(self.url(&format!("/v1/tasks/{task_id}"))))?.json()?)
    }

    /// Ends the open tasks of a job. A machine that runs one of them kills it.
    pub fn cancel_job(&self, job_id: &str) -> Result<()> {
        self.send(self.http.post(self.address(&["jobs", job_id, "cancel"])?))?;

        Ok(())
    }

    /// Deletes the files that a finished job left. Its log and its history stay.
    pub fn free_job(&self, job_id: &str) -> Result<FreedStorage> {
        Ok(self.send(self.http.delete(self.address(&["jobs", job_id, "files"])?))?.json()?)
    }

    /// Deletes the files that all the stages of a finished workflow left.
    pub fn free_workflow(&self, id: &str) -> Result<FreedStorage> {
        Ok(self.send(self.http.delete(self.address(&["workflows", id, "files"])?))?.json()?)
    }

    pub fn job(&self, job_id: &str) -> Result<JobInfo> {
        Ok(self.send(self.http.get(self.address(&["jobs", job_id])?))?.json()?)
    }

    /// The counts of a job without its tasks. A server of an earlier version sends the tasks all the same.
    pub fn job_counts(&self, job_id: &str) -> Result<JobInfo> {
        let mut url = self.address(&["jobs", job_id])?;

        url.query_pairs_mut().append_pair("compact", "true");

        Ok(self.send(self.http.get(url))?.json()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_accepts_its_version_and_the_one_before() {
        assert_eq!(refusal(3, 3), None);
        assert_eq!(refusal(2, 3), None);
        assert!(refusal(1, 3).unwrap().contains("update the agent"));
        assert!(refusal(4, 3).unwrap().contains("update the server"));
    }

    #[test]
    fn a_name_stays_one_part_of_the_address() {
        let client = Client::new("https://host/synapse/", "").unwrap();
        let path = |name: &str| client.file(7, "outputs", name).unwrap().to_string();

        assert_eq!(path("re#port.txt"), "https://host/synapse/v1/tasks/7/outputs/re%23port.txt");
        assert_eq!(path("a?b/c 100%"), "https://host/synapse/v1/tasks/7/outputs/a%3Fb%2Fc%20100%25");
    }
}
