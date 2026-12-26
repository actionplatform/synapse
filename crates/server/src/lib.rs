mod auth;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use synapse_protocol::{
    Assignment, Completion, JobInfo, LimitsSpec, ModuleResponse, NewTask, NewTaskResponse,
    NodeInfo, RegisterRequest, RegisterResponse, TaskInfo, LEASE_SECS,
};
use tokio::net::TcpListener;
use tokio::sync::Notify;

use auth::{Caller, Registry};
use synapse_protocol::identity::safe_name;

const MAX_ATTEMPTS: u32 = 3;
const ONLINE_SECS: u64 = 15;
const GONE_SECS: u64 = 30;
const REPLACE_SECS: u64 = 3;
const MAX_BODY: usize = 1 << 30;

enum Status {
    Staging,
    Pending,
    Leased {
        agent: String,
        attempt: u64,
        expires: Instant,
    },
    Done,
    Failed,
}

struct Task {
    job_id: String,
    module_sha: String,
    args: Vec<String>,
    input_names: Vec<String>,
    limits: LimitsSpec,
    inputs: HashMap<String, Bytes>,
    outputs: HashMap<String, Bytes>,
    status: Status,
    attempts: u32,
    agent: Option<String>,
    elapsed_ms: Option<u64>,
    outcome: Option<String>,
    command: Option<String>,
    runs_on: Vec<String>,
    image: Option<String>,
    env: BTreeMap<String, String>,
}

struct Agent {
    request: RegisterRequest,
    last_seen: Instant,
    completed: u64,
    key: String,
}

#[derive(Default)]
struct Inner {
    next_task: u64,
    next_agent: u64,
    tasks: BTreeMap<u64, Task>,
    agents: HashMap<String, Agent>,
    modules: HashMap<String, Bytes>,
}

struct Shared {
    token: String,
    join_token: String,
    registry: Registry,
    inner: Mutex<Inner>,
    notify: Notify,
}

type App = Arc<Shared>;

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn claim(&self, agent_id: &str) -> Option<Assignment> {
        let mut inner = self.lock();

        let agent = inner.agents.get_mut(agent_id)?;
        agent.last_seen = Instant::now();

        let shell = agent.request.shell;
        let labels = agent.request.labels.clone();

        let total = agent.request.memory_mb;
        let reserved: u64 = inner
            .tasks
            .values()
            .filter(|task| task.command.is_some())
            .filter(|task| matches!(&task.status, Status::Leased { agent, .. } if agent == agent_id))
            .map(|task| task.limits.memory_mb)
            .sum();

        let (id, task) = inner
            .tasks
            .iter_mut()
            .find(|(_, task)| {
                matches!(task.status, Status::Pending)
                    && (shell || task.command.is_none())
                    && task.runs_on.iter().all(|label| labels.contains(label))
                    && (task.command.is_none() || reserved + task.limits.memory_mb <= total)
            })?;

        task.attempts += 1;

        let attempt = task.attempts as u64;

        task.status = Status::Leased {
            agent: agent_id.to_string(),
            attempt,
            expires: Instant::now() + Duration::from_secs(LEASE_SECS),
        };

        Some(Assignment {
            task_id: *id,
            attempt_id: attempt,
            module_sha: task.module_sha.clone(),
            args: task.args.clone(),
            input_names: task.input_names.clone(),
            limits: task.limits.clone(),
            command: task.command.clone(),
            image: task.image.clone(),
            env: task.env.clone(),
        })
    }

    fn reap(&self) {
        let mut inner = self.lock();
        let now = Instant::now();
        let mut released = false;

        for task in inner.tasks.values_mut() {
            let expired = matches!(task.status, Status::Leased { expires, .. } if expires < now);

            if !expired {
                continue;
            }

            if task.attempts >= MAX_ATTEMPTS || task.command.is_some() {
                task.status = Status::Failed;
                task.outcome = Some("lease expired, attempts exhausted".into());
            } else {
                task.status = Status::Pending;
                released = true;
            }
        }

        drop(inner);

        if released {
            self.notify.notify_waiters();
        }
    }
}

pub struct Options {
    pub token: String,
    pub join_token: Option<String>,
    pub registry: Option<PathBuf>,
}

pub async fn serve(bind: &str, options: Options) -> std::io::Result<()> {
    let shared: App = Arc::new(Shared {
        join_token: options.join_token.unwrap_or_else(|| options.token.clone()),
        token: options.token,
        registry: Registry::load(options.registry)?,
        inner: Mutex::new(Inner::default()),
        notify: Notify::new(),
    });

    let reaper = shared.clone();

    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            reaper.reap();
        }
    });

    let app = Router::new()
        .route("/v1/agents/register", post(register))
        .route("/v1/nodes", get(nodes))
        .route("/v1/nodes/{key}/revoke", post(revoke))
        .route("/v1/modules", put(put_module))
        .route("/v1/modules/{sha}", get(get_module))
        .route("/v1/tasks", post(create_task))
        .route("/v1/tasks/next", get(next_task))
        .route("/v1/tasks/{id}/inputs/{name}", put(put_input).get(get_input))
        .route("/v1/tasks/{id}/ready", post(ready))
        .route("/v1/tasks/{id}/heartbeat", post(heartbeat))
        .route("/v1/tasks/{id}/outputs/{name}", put(put_output).get(get_output))
        .route("/v1/tasks/{id}/complete", post(complete))
        .route("/v1/jobs/{id}", get(job))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .route("/v1/jobs", get(jobs))
        .layer(middleware::from_fn_with_state(shared.clone(), auth::auth))
        .route("/", get(dashboard))
        .with_state(shared);

    let listener = TcpListener::bind(bind).await?;
    println!("synapse server listening on {}", listener.local_addr()?);

    axum::serve(listener, app).await
}

async fn register(
    State(app): State<App>,
    Extension(Caller(key)): Extension<Caller>,
    Json(request): Json<RegisterRequest>,
) -> Json<RegisterResponse> {
    let key = key.unwrap_or_default();
    let mut inner = app.lock();

    drop_stale(&mut inner, &request, &key);

    inner.next_agent += 1;

    let agent_id = format!("a-{}", inner.next_agent);

    println!(
        "agent {agent_id} registered: {} ({} {}, {} cpus, {} MB)",
        request.name, request.os, request.arch, request.cpus, request.memory_mb
    );

    inner.agents.insert(
        agent_id.clone(),
        Agent {
            request,
            key,
            last_seen: Instant::now(),
            completed: 0,
        },
    );

    Json(RegisterResponse { agent_id })
}

fn running(inner: &Inner, agent_id: &str) -> usize {
    inner
        .tasks
        .values()
        .filter(|task| matches!(&task.status, Status::Leased { agent, .. } if agent == agent_id))
        .count()
}

fn drop_stale(inner: &mut Inner, request: &RegisterRequest, key: &str) {
    let stale: Vec<String> = inner
        .agents
        .iter()
        .filter(|(id, agent)| {
            agent.key == key
                && agent.request.name == request.name
                && agent.last_seen.elapsed().as_secs() >= REPLACE_SECS
                && running(inner, id) == 0
        })
        .map(|(id, _)| id.clone())
        .collect();

    for id in stale {
        inner.agents.remove(&id);
    }
}

async fn nodes(State(app): State<App>) -> Json<Vec<NodeInfo>> {
    let inner = app.lock();
    let now = Instant::now();

    let mut list: Vec<NodeInfo> = inner
        .agents
        .iter()
        .filter(|(id, agent)| {
            now.duration_since(agent.last_seen).as_secs() <= GONE_SECS || running(&inner, id) > 0
        })
        .map(|(id, agent)| {
            let idle = now.duration_since(agent.last_seen).as_secs();

            let state = match idle {
                s if s <= ONLINE_SECS => "online",
                s if s <= GONE_SECS => "unknown",
                _ => "lost",
            };

            let running = running(&inner, id);

            NodeInfo {
                agent_id: id.clone(),
                name: agent.request.name.clone(),
                os: agent.request.os.clone(),
                arch: agent.request.arch.clone(),
                cpus: agent.request.cpus,
                memory_mb: agent.request.memory_mb,
                state: if state == "online" && running > 0 { "busy".into() } else { state.into() },
                running,
                completed: agent.completed,
                last_seen_secs: idle,
                shell: agent.request.shell,
                key: agent.key.chars().take(12).collect(),
                labels: agent.request.labels.clone(),
            }
        })
        .collect();

    list.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));

    Json(list)
}

async fn put_module(State(app): State<App>, body: Bytes) -> Json<ModuleResponse> {
    let sha = hex::encode(Sha256::digest(&body));

    app.lock().modules.insert(sha.clone(), body);

    Json(ModuleResponse { sha })
}

async fn get_module(State(app): State<App>, Path(sha): Path<String>) -> Response {
    match app.lock().modules.get(&sha) {
        Some(bytes) => bytes.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn create_task(State(app): State<App>, Json(request): Json<NewTask>) -> Response {
    let mut inner = app.lock();

    if request.command.is_none() && !inner.modules.contains_key(&request.module_sha) {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }

    inner.next_task += 1;

    let task_id = inner.next_task;

    inner.tasks.insert(
        task_id,
        Task {
            job_id: request.job_id,
            module_sha: request.module_sha,
            args: request.args,
            input_names: request.input_names,
            limits: request.limits,
            command: request.command,
            runs_on: request.runs_on,
            image: request.image,
            env: request.env,
            inputs: HashMap::new(),
            outputs: HashMap::new(),
            status: Status::Staging,
            attempts: 0,
            agent: None,
            elapsed_ms: None,
            outcome: None,
        },
    );

    Json(NewTaskResponse { task_id }).into_response()
}

async fn put_input(
    State(app): State<App>,
    Path((id, name)): Path<(u64, String)>,
    body: Bytes,
) -> StatusCode {
    if !safe_name(&name) {
        return StatusCode::BAD_REQUEST;
    }

    match app.lock().tasks.get_mut(&id) {
        Some(task) => {
            task.inputs.insert(name, body);
            StatusCode::OK
        }
        None => StatusCode::NOT_FOUND,
    }
}

async fn get_input(State(app): State<App>, Path((id, name)): Path<(u64, String)>) -> Response {
    let inner = app.lock();

    match inner.tasks.get(&id).and_then(|task| task.inputs.get(&name)) {
        Some(bytes) => bytes.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn ready(State(app): State<App>, Path(id): Path<u64>) -> StatusCode {
    let status = {
        let mut inner = app.lock();

        match inner.tasks.get_mut(&id) {
            Some(task) if task.input_names.iter().all(|name| task.inputs.contains_key(name)) => {
                task.status = Status::Pending;
                StatusCode::OK
            }
            Some(_) => StatusCode::UNPROCESSABLE_ENTITY,
            None => StatusCode::NOT_FOUND,
        }
    };

    if status == StatusCode::OK {
        app.notify.notify_waiters();
    }

    status
}

#[derive(Deserialize)]
struct NextQuery {
    agent_id: String,
    wait: Option<u64>,
}

fn owns(app: &App, caller: &Caller, agent_id: &str) -> bool {
    app.lock()
        .agents
        .get(agent_id)
        .is_some_and(|agent| caller.0.as_deref() == Some(agent.key.as_str()))
}

async fn revoke(State(app): State<App>, Path(prefix): Path<String>) -> StatusCode {
    let key = match app.registry.revoke(&prefix) {
        Ok(key) => key,
        Err(status) => return status,
    };

    let mut inner = app.lock();
    let inner = &mut *inner;

    let gone: Vec<String> = inner
        .agents
        .iter()
        .filter(|(_, agent)| agent.key == key)
        .map(|(id, _)| id.clone())
        .collect();

    for task in inner.tasks.values_mut() {
        if matches!(&task.status, Status::Leased { agent, .. } if gone.contains(agent)) {
            task.status = Status::Failed;
            task.outcome = Some("node revoked".into());
        }
    }

    for id in gone {
        inner.agents.remove(&id);
    }

    StatusCode::OK
}

async fn next_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<NextQuery>,
) -> Response {
    if !owns(&app, &caller, &query.agent_id) {
        return StatusCode::NOT_FOUND.into_response();
    }

    let deadline = Instant::now() + Duration::from_secs(query.wait.unwrap_or(25).min(50));

    loop {
        let notified = app.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        if let Some(assignment) = app.claim(&query.agent_id) {
            return Json(assignment).into_response();
        }

        let remaining = deadline.saturating_duration_since(Instant::now());

        if remaining.is_zero() {
            return StatusCode::NO_CONTENT.into_response();
        }

        let _ = tokio::time::timeout(remaining.min(Duration::from_secs(1)), notified).await;
    }
}

#[derive(Deserialize)]
struct HeartbeatQuery {
    agent_id: String,
    attempt_id: u64,
}

async fn heartbeat(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Query(query): Query<HeartbeatQuery>,
) -> StatusCode {
    if !owns(&app, &caller, &query.agent_id) {
        return StatusCode::FORBIDDEN;
    }

    let mut inner = app.lock();

    if let Some(agent) = inner.agents.get_mut(&query.agent_id) {
        agent.last_seen = Instant::now();
    }

    match inner.tasks.get_mut(&id).map(|task| &mut task.status) {
        Some(Status::Leased {
            agent,
            attempt,
            expires,
        }) if *agent == query.agent_id && *attempt == query.attempt_id => {
            *expires = Instant::now() + Duration::from_secs(LEASE_SECS);
            StatusCode::OK
        }
        Some(_) => StatusCode::CONFLICT,
        None => StatusCode::NOT_FOUND,
    }
}

async fn put_output(
    State(app): State<App>,
    Path((id, name)): Path<(u64, String)>,
    body: Bytes,
) -> StatusCode {
    if !safe_name(&name) {
        return StatusCode::BAD_REQUEST;
    }

    match app.lock().tasks.get_mut(&id) {
        Some(task) if !matches!(task.status, Status::Done) => {
            task.outputs.insert(name, body);
            StatusCode::OK
        }
        Some(_) => StatusCode::CONFLICT,
        None => StatusCode::NOT_FOUND,
    }
}

async fn get_output(State(app): State<App>, Path((id, name)): Path<(u64, String)>) -> Response {
    let inner = app.lock();

    match inner.tasks.get(&id).and_then(|task| task.outputs.get(&name)) {
        Some(bytes) => bytes.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn complete(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Json(completion): Json<Completion>,
) -> StatusCode {
    if !owns(&app, &caller, &completion.agent_id) {
        return StatusCode::FORBIDDEN;
    }

    let status = {
        let mut inner = app.lock();

        let inner = &mut *inner;

        let Some(task) = inner.tasks.get_mut(&id) else {
            return StatusCode::NOT_FOUND;
        };

        if matches!(task.status, Status::Done) {
            println!("task {id}: duplicate result from {} discarded", completion.agent_id);
            return StatusCode::CONFLICT;
        }

        task.outcome = Some(completion.outcome.clone());
        task.agent = Some(completion.agent_id.clone());
        task.elapsed_ms = Some(completion.elapsed_ms);

        if completion.completed {
            task.inputs.clear();
            task.status = Status::Done;
            if let Some(agent) = inner.agents.get_mut(&completion.agent_id) {
                agent.completed += 1;
            }

            println!(
                "task {id}: done by {} in {} ms",
                completion.agent_id, completion.elapsed_ms
            );
        } else if task.attempts >= MAX_ATTEMPTS || task.command.is_some() {
            task.status = Status::Failed;
            println!("task {id}: failed ({})", completion.outcome);
        } else {
            task.status = Status::Pending;
            println!("task {id}: attempt {} failed ({}), requeued", task.attempts, completion.outcome);
        }

        StatusCode::OK
    };

    app.notify.notify_waiters();

    status
}

async fn dashboard() -> axum::response::Html<&'static str> {
    axum::response::Html(include_str!("dashboard.html"))
}

async fn job(State(app): State<App>, Path(id): Path<String>) -> Json<JobInfo> {
    let inner = app.lock();

    Json(job_info(&inner, &id))
}

async fn jobs(State(app): State<App>) -> Json<Vec<JobInfo>> {
    let inner = app.lock();

    let mut ids: Vec<String> = Vec::new();

    for task in inner.tasks.values() {
        if !ids.contains(&task.job_id) {
            ids.push(task.job_id.clone());
        }
    }

    ids.reverse();
    ids.truncate(10);

    Json(ids.iter().map(|id| job_info(&inner, id)).collect())
}

fn job_info(inner: &Inner, id: &str) -> JobInfo {
    let mut info = JobInfo {
        job_id: id.to_string(),
        total: 0,
        staging: 0,
        pending: 0,
        running: 0,
        done: 0,
        failed: 0,
        tasks: Vec::new(),
    };

    for (task_id, task) in inner.tasks.iter().filter(|(_, task)| task.job_id == id) {
        info.total += 1;

        let label = match task.status {
            Status::Staging => {
                info.staging += 1;
                "staging"
            }
            Status::Pending => {
                info.pending += 1;
                "pending"
            }
            Status::Leased { .. } => {
                info.running += 1;
                "running"
            }
            Status::Done => {
                info.done += 1;
                "done"
            }
            Status::Failed => {
                info.failed += 1;
                "failed"
            }
        };

        let agent = task
            .agent
            .as_ref()
            .map(|agent_id| match inner.agents.get(agent_id) {
                Some(agent) => agent.request.name.clone(),
                None => agent_id.clone(),
            });

        let mut outputs: Vec<String> = task.outputs.keys().cloned().collect();
        outputs.sort();

        info.tasks.push(TaskInfo {
            task_id: *task_id,
            status: label.into(),
            attempts: task.attempts,
            agent,
            elapsed_ms: task.elapsed_ms,
            outcome: task.outcome.clone(),
            outputs,
        });
    }

    info
}
