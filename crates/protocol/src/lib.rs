pub mod identity;

use std::time::Duration;

use anyhow::{anyhow, Result};
use reqwest::blocking::{Client as Http, RequestBuilder, Response};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};

use identity::Identity;

pub const LEASE_SECS: u64 = 30;
pub const HEARTBEAT_SECS: u64 = 10;
pub const POLL_SECS: u64 = 25;
const TRANSFER_SECS: u64 = 900;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RegisterRequest {
    pub name: String,
    pub os: String,
    pub arch: String,
    pub cpus: usize,
    pub memory_mb: u64,
    #[serde(default)]
    pub shell: bool,
    #[serde(default)]
    pub labels: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RegisterResponse {
    pub agent_id: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct LimitsSpec {
    pub memory_mb: u64,
    pub fuel: u64,
    pub timeout_secs: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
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
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NewTaskResponse {
    pub task_id: u64,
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
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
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
    #[serde(default)]
    pub key: String,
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

#[derive(Debug)]
pub struct Rejected(pub StatusCode);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "server answered {}", self.0)
    }
}

impl std::error::Error for Rejected {}

pub struct Client {
    base: String,
    token: String,
    identity: Option<Identity>,
    http: Http,
}

impl Client {
    pub fn new(base: &str, token: &str) -> Result<Self> {
        let http = Http::builder()
            .timeout(Duration::from_secs(POLL_SECS + 35))
            .build()?;

        Ok(Self {
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
            identity: None,
            http,
        })
    }

    pub fn with_identity(mut self, identity: Identity) -> Self {
        self.identity = Some(identity);
        self
    }

    pub fn identity(&self) -> Option<Identity> {
        self.identity.clone()
    }

    fn signed(&self, identity: &Identity, request: RequestBuilder) -> Result<Response> {
        let mut request = request.build()?;
        let time = identity::now();
        let url = request.url();

        let target = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_string(),
        };

        let body = request.body().and_then(|body| body.as_bytes()).unwrap_or_default();
        let signature = identity.sign(request.method().as_str(), &target, time, body);
        let registering = url.path().ends_with("/v1/agents/register");
        let headers = request.headers_mut();

        headers.insert(identity::KEY_HEADER, identity.public_key().parse()?);
        headers.insert(identity::TIME_HEADER, time.to_string().parse()?);
        headers.insert(identity::SIGNATURE_HEADER, signature.parse()?);

        if registering {
            headers.insert(identity::JOIN_HEADER, self.token.parse()?);
        }

        Ok(self.http.execute(request)?)
    }

    pub fn revoke(&self, key: &str) -> Result<()> {
        self.send(self.http.post(self.url(&format!("/v1/nodes/{key}/revoke"))))?;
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

    fn transfer(&self, request: RequestBuilder) -> Result<Response> {
        self.send(request.timeout(Duration::from_secs(TRANSFER_SECS)))
    }

    fn send(&self, request: RequestBuilder) -> Result<Response> {
        let response = match &self.identity {
            Some(identity) => self.signed(identity, request)?,
            None => request.bearer_auth(&self.token).send()?,
        };

        if response.status().is_success() {
            Ok(response)
        } else {
            Err(anyhow!(Rejected(response.status())))
        }
    }

    pub fn register(&self, request: &RegisterRequest) -> Result<RegisterResponse> {
        let response = self.send(self.http.post(self.url("/v1/agents/register")).json(request))?;
        Ok(response.json()?)
    }

    pub fn nodes(&self) -> Result<Vec<NodeInfo>> {
        Ok(self.send(self.http.get(self.url("/v1/nodes")))?.json()?)
    }

    pub fn put_module(&self, bytes: Vec<u8>) -> Result<ModuleResponse> {
        Ok(self
            .transfer(self.http.put(self.url("/v1/modules")).body(bytes))?
            .json()?)
    }

    pub fn get_module(&self, sha: &str) -> Result<Vec<u8>> {
        Ok(self
            .transfer(self.http.get(self.url(&format!("/v1/modules/{sha}"))))?
            .bytes()?
            .to_vec())
    }

    pub fn create_task(&self, task: &NewTask) -> Result<NewTaskResponse> {
        Ok(self
            .send(self.http.post(self.url("/v1/tasks")).json(task))?
            .json()?)
    }

    pub fn put_input(&self, task_id: u64, name: &str, bytes: Vec<u8>) -> Result<()> {
        self.transfer(
            self.http
                .put(self.url(&format!("/v1/tasks/{task_id}/inputs/{name}")))
                .body(bytes),
        )?;
        Ok(())
    }

    pub fn ready(&self, task_id: u64) -> Result<()> {
        self.send(self.http.post(self.url(&format!("/v1/tasks/{task_id}/ready"))))?;
        Ok(())
    }

    pub fn next(&self, agent_id: &str) -> Result<Option<Assignment>> {
        let response = self.send(self.http.get(self.url(&format!(
            "/v1/tasks/next?agent_id={agent_id}&wait={POLL_SECS}"
        ))))?;

        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }

        Ok(Some(response.json()?))
    }

    pub fn get_input(&self, task_id: u64, name: &str) -> Result<Vec<u8>> {
        Ok(self
            .transfer(
                self.http
                    .get(self.url(&format!("/v1/tasks/{task_id}/inputs/{name}"))),
            )?
            .bytes()?
            .to_vec())
    }

    pub fn heartbeat(&self, task_id: u64, agent_id: &str, attempt_id: u64) -> Result<()> {
        self.send(self.http.post(self.url(&format!(
            "/v1/tasks/{task_id}/heartbeat?agent_id={agent_id}&attempt_id={attempt_id}"
        ))))?;
        Ok(())
    }

    pub fn put_output(&self, task_id: u64, name: &str, bytes: Vec<u8>) -> Result<()> {
        self.transfer(
            self.http
                .put(self.url(&format!("/v1/tasks/{task_id}/outputs/{name}")))
                .body(bytes),
        )?;
        Ok(())
    }

    pub fn complete(&self, task_id: u64, completion: &Completion) -> Result<()> {
        self.send(
            self.http
                .post(self.url(&format!("/v1/tasks/{task_id}/complete")))
                .json(completion),
        )?;
        Ok(())
    }

    pub fn get_output(&self, task_id: u64, name: &str) -> Result<Vec<u8>> {
        Ok(self
            .transfer(
                self.http
                    .get(self.url(&format!("/v1/tasks/{task_id}/outputs/{name}"))),
            )?
            .bytes()?
            .to_vec())
    }

    pub fn job(&self, job_id: &str) -> Result<JobInfo> {
        Ok(self
            .send(self.http.get(self.url(&format!("/v1/jobs/{job_id}"))))?
            .json()?)
    }
}
