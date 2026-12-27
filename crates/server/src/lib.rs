mod account;
mod address;
mod auth;
mod controller;
mod database;
mod history;
mod journal;
mod limits;
mod live;
mod mail;
mod nonces;
mod placement;
mod rate;
mod store;
mod usage;
mod worker;
mod workflow;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use synapse_protocol::identity::{now, safe_name};
use synapse_protocol::{
    ClusterInfo, Completion, JobInfo, ModuleResponse, NewTask, NewTaskResponse, NodeInfo, RegisterRequest,
    RegisterResponse, TaskDetail, TaskInfo, incompatible, LEASE_SECS,
};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use account::Accounts;
use auth::{Caller, Registry};
use database::Database;
use history::{ChunkQuery, JobDetail, JobPage, JobQuery, LogChunk, TaskPage, TaskQuery};
use journal::Journal;
use limits::{Denied, Uploads};
use nonces::Nonces;
use placement::ONLINE;
use rate::Rates;
use store::{file_size, Status, Store, Task, FORGET_PAUSED, LOG_NAME};

pub use database::Storage;
pub use limits::{Limits, MIB};
pub use mail::{Mail, Smtp};

const GONE_SECS: u64 = 30;
const RECENT_JOBS: usize = 10;
const MAX_NAME: usize = 255;
const MAX_OUTCOME: usize = 4096;
const MAX_LABELS: usize = 100;
const INLINE_DIGEST: usize = 64 << 10;

const NO_JOB: Denied = (StatusCode::NOT_FOUND, "no such job");
const NO_AGENT: Denied = (StatusCode::NOT_FOUND, "no such agent");
const NO_TASK: Denied = (StatusCode::NOT_FOUND, "no such task");
const NOT_LEASED: Denied = (StatusCode::CONFLICT, "the task is not leased to this agent");
const NOT_YOURS: Denied = (StatusCode::FORBIDDEN, "this agent id belongs to another node");

struct Shared {
    limits: Limits,
    registry: Registry,
    journal: Journal,
    uploads: Uploads,
    rates: Rates,
    nonces: Nonces,
    accounts: Accounts,
    hosts: Vec<String>,
    store: Mutex<Store>,
}

type App = Arc<Shared>;

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Default)]
pub struct Options {
    /// The file of node keys when the state is in memory. A new SQLite file starts with its keys.
    pub registry: Option<PathBuf>,
    pub storage: Storage,
    /// The id of a cluster that existed before the owners, accepted even when the state does not know it.
    pub cluster: Option<String>,
    /// The names agents reach the server by. Empty to trust the name in each request.
    pub hosts: Vec<String>,
    pub limits: Limits,
    /// How the owners receive the link that sets a new password.
    pub mail: Option<Mail>,
    /// The folder for the key that lets `synapse reset-password` run on this machine.
    pub local_keys: Option<PathBuf>,
}

/// The file with the key of the server on this port.
pub fn local_key_file(folder: &std::path::Path, port: u16) -> PathBuf {
    folder.join(format!("server-{port}.key"))
}

pub async fn serve(bind: &str, options: Options) -> std::io::Result<()> {
    let listener = TcpListener::bind(bind).await?;
    println!("synapse server listening on {}", listener.local_addr()?);

    let (stop, stopped) = oneshot::channel();

    tokio::spawn(async move {
        terminated().await;
        let _ = stop.send(());
    });

    serve_until(listener, options, stopped).await
}

#[cfg(unix)]
async fn terminated() {
    use tokio::signal::unix::{signal, SignalKind};

    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => {
            terminate.recv().await;
        }
        Err(_) => std::future::pending().await,
    }
}

#[cfg(not(unix))]
async fn terminated() {
    std::future::pending().await
}

/// Serves until `stop` receives a message, then waits for the last changes to be saved.
pub async fn serve_until(
    listener: TcpListener,
    options: Options,
    stop: oneshot::Receiver<()>,
) -> std::io::Result<()> {
    let database = Database::open(&options.storage).await?;

    let (journal, registry, store, writer) = match database {
        Some(mut database) => {
            let (journal, inbox) = Journal::open();
            let registry = Registry::durable(journal.clone());
            let mut store = Store::new(options.limits.clone(), journal.clone());

            database.load(&registry, &mut store).await?;

            if let Storage::Sqlite(_) = &options.storage {
                registry.import(options.registry)?;
            }

            (journal, registry, store, Some(tokio::spawn(database.write_all(inbox))))
        }
        None => {
            let journal = Journal::default();
            let store = Store::new(options.limits.clone(), journal.clone());

            (journal, Registry::load(options.registry)?, store, None)
        }
    };

    if let Some(cluster) = &options.cluster {
        registry.keep(cluster).await?;
    }

    match &options.storage {
        Storage::Memory => println!("state is kept in memory"),
        Storage::Sqlite(path) => println!("state is kept in {}", path.display()),
        Storage::Postgres(_) => println!("state is kept in PostgreSQL"),
    }

    let port = listener.local_addr()?.port();
    let local_key = options.local_keys.and_then(|folder| account::write_local_key(&local_key_file(&folder, port)));

    let shared: App = Arc::new(Shared {
        registry,
        journal: journal.clone(),
        uploads: Uploads::default(),
        rates: Rates::new(&options.limits),
        nonces: Nonces::default(),
        accounts: Accounts::new(options.mail, local_key),
        hosts: options.hosts.iter().map(|host| host.to_ascii_lowercase()).collect(),
        store: Mutex::new(store),
        limits: options.limits,
    });

    let writing = async {
        match writer {
            Some(writer) => writer.await.unwrap_or_else(|error| Err(std::io::Error::other(error))),
            None => std::future::pending().await,
        }
    };

    let cleaned = shared.clone();

    let mut reaper = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            cleaned.lock().reap();
            cleaned.rates.forget_full();
            cleaned.accounts.forget_old();
            cleaned.nonces.forget_expired(now());
        }
    });

    let open = Router::new()
        .route("/v1/sessions", post(account::sign_in))
        .route("/v1/password/forgot", post(account::forgot))
        .route("/v1/password/reset", post(account::reset))
        .route("/v1/password/local", post(account::reset_here))
        .layer(middleware::from_fn_with_state(shared.clone(), auth::open));

    let app = Router::new()
        .route("/v1/cluster", post(account::create).get(cluster))
        .route("/v1/sessions/end", post(account::sign_out))
        .route("/v1/password", post(account::change))
        .route("/v1/agents/register", post(register))
        .route("/v1/agents/usage", post(usage::report))
        .route("/v1/agents/pause", post(pause))
        .route("/v1/nodes", get(nodes))
        .route("/v1/nodes/{key}/revoke", post(revoke))
        .route("/v1/nodes/{key}/drain", post(drain))
        .route("/v1/nodes/{key}/resume", post(resume))
        .route("/v1/modules", put(put_module))
        .route("/v1/modules/{sha}", get(get_module))
        .route("/v1/tasks", post(create_task))
        .route("/v1/tasks/next", get(next_task))
        .route("/v1/tasks/{id}", get(task_detail))
        .route("/v1/tasks/{id}/inputs/{name}", put(put_input).get(get_input))
        .route("/v1/tasks/{id}/ready", post(ready))
        .route("/v1/tasks/{id}/release", post(release))
        .route("/v1/tasks/{id}/heartbeat", post(heartbeat))
        .route("/v1/tasks/{id}/outputs/{name}", put(put_output).get(get_output))
        .route("/v1/tasks/{id}/log", post(append_log).get(get_log))
        .route("/v1/tasks/{id}/complete", post(complete))
        .route("/v1/workflows", post(controller::create).get(controller::list))
        .route("/v1/workflows/{id}", get(controller::read))
        .route("/v1/workflows/{id}/cancel", post(controller::cancel))
        .route("/v1/jobs", get(jobs))
        .route("/v1/jobs/{id}", get(job))
        .route("/v1/history", get(history_jobs))
        .route("/v1/history/{job}", get(history_job))
        .route("/v1/history/{job}/tasks", get(history_tasks))
        .route("/v1/history/{job}/tasks/{task}", get(history_task))
        .route("/v1/history/{job}/tasks/{task}/log", get(history_log))
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn_with_state(shared.clone(), auth::auth))
        .merge(open)
        .route("/", get(service))
        .route("/join", get(worker::page))
        .route("/worker/{*path}", get(worker::file))
        .layer(middleware::from_fn(journal::track))
        .with_state(shared);

    let ended = tokio::select! {
        served = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()) => served,
        written = writing => written,
        reaped = &mut reaper => reaped.map_err(std::io::Error::other),
        Ok(()) = stop => {
            let _ = journal.saved().await;

            Ok(())
        }
    };

    reaper.abort();

    ended
}

async fn service() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "service": "synapse-server", "version": env!("CARGO_PKG_VERSION") }))
}

async fn cluster(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<ClusterInfo> {
    let store = app.lock();
    let (nodes, bytes) = store
        .get(&caller.cluster)
        .map_or((0, 0), |cluster| (cluster.agents.len(), cluster.bytes));

    Json(ClusterInfo {
        id: caller.cluster.chars().take(12).collect(),
        email: app.registry.owner(&caller.cluster).map(|owner| owner.email),
        join_token: caller.join_token,
        nodes,
        max_nodes: app.limits.cluster_nodes,
        storage_bytes: bytes,
        max_storage_bytes: app.limits.cluster_bytes,
        max_upload_bytes: app.limits.upload_bytes,
        retention_secs: app.limits.retention.as_secs(),
    })
}

async fn register(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Json(request): Json<RegisterRequest>,
) -> Result<Json<RegisterResponse>, Denied> {
    if let Some(reason) = incompatible(request.protocol) {
        return Err((StatusCode::UPGRADE_REQUIRED, reason));
    }

    let texts = [&request.name, &request.os, &request.arch];

    let names = request.labels.iter().chain(&request.taints);

    if names.clone().count() > MAX_LABELS || texts.into_iter().chain(names).any(|text| text.len() > MAX_NAME) {
        return Err((StatusCode::BAD_REQUEST, "the name or the labels of the node are too long"));
    }

    let key = caller.key.unwrap_or_default();

    let agent_id = {
        let mut store = app.lock();
        let drained = app.registry.drained(&caller.cluster, &key);

        store.register(&caller.cluster, &key, request, drained)?
    };

    app.journal.saved().await?;

    println!("cluster {}: agent {agent_id} registered", &caller.cluster[..12]);

    Ok(Json(RegisterResponse { agent_id }))
}

async fn nodes(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<Vec<NodeInfo>> {
    let store = app.lock();

    let Some(cluster) = store.get(&caller.cluster) else {
        return Json(Vec::new());
    };

    let mut list: Vec<NodeInfo> = cluster
        .agents
        .iter()
        .map(|(id, agent)| (id, agent, agent.last_seen.elapsed().as_secs(), cluster.running(id)))
        .filter(|(_, agent, idle, running)| {
            let listed = if agent.paused { FORGET_PAUSED.as_secs() } else { GONE_SECS };

            *idle <= listed || *running > 0
        })
        .map(|(id, agent, idle, running)| {
            let (usage, history) = agent.meter.read(Instant::now());
            let state = match idle {
                _ if agent.paused => "paused",
                idle if idle <= ONLINE.as_secs() && running > 0 => "busy",
                idle if idle <= ONLINE.as_secs() => "online",
                idle if idle <= LEASE_SECS + app.limits.grace.as_secs() => "unknown",
                _ => "lost",
            };

            NodeInfo {
                agent_id: id.clone(),
                name: agent.request.name.clone(),
                os: agent.request.os.clone(),
                arch: agent.request.arch.clone(),
                cpus: agent.request.cpus,
                memory_mb: agent.request.memory_mb,
                state: state.into(),
                running,
                completed: agent.completed,
                last_seen_secs: idle,
                shell: agent.request.shell,
                key: agent.key.chars().take(12).collect(),
                labels: agent.request.labels.clone(),
                taints: agent.request.taints.clone(),
                on_battery: agent.request.on_battery,
                drained: agent.drained,
                reputation: cluster.reputation(&agent.key),
                usage,
                history,
            }
        })
        .collect();

    list.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));

    Json(list)
}

async fn revoke(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(prefix): Path<String>,
) -> Result<StatusCode, Denied> {
    let key = app.registry.revoke(&caller.cluster, &prefix).await?;

    {
        let mut store = app.lock();

        if let Some(cluster) = store.get_mut(&caller.cluster) {
            cluster.expel(&key, app.limits.retry_delay);
        }

        store.advance(&caller.cluster);
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

async fn drain(state: State<App>, caller: Extension<Caller>, key: Path<String>) -> Result<StatusCode, Denied> {
    set_drained(state, caller, key, true).await
}

async fn resume(state: State<App>, caller: Extension<Caller>, key: Path<String>) -> Result<StatusCode, Denied> {
    set_drained(state, caller, key, false).await
}

async fn set_drained(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(prefix): Path<String>,
    drained: bool,
) -> Result<StatusCode, Denied> {
    let key = app.registry.drain(&caller.cluster, &prefix, drained).await?;

    {
        let mut store = app.lock();
        let drained = app.registry.drained(&caller.cluster, &key);

        if let Some(cluster) = store.get_mut(&caller.cluster) {
            cluster.drain(&key, drained);
        }
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

async fn put_module(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<ModuleResponse>, Denied> {
    let sha = digest(&body).await?;

    app.lock().put_module(&caller.cluster, &sha, body)?;
    app.journal.saved().await?;

    Ok(Json(ModuleResponse { sha }))
}

async fn get_module(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(sha): Path<String>,
) -> Result<Bytes, Denied> {
    app.lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.module(&sha, caller.key.as_deref()))
        .ok_or((StatusCode::NOT_FOUND, "no such module"))
}

async fn create_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<NewTaskResponse>, Denied> {
    let spec: NewTask =
        serde_json::from_slice(&body).map_err(|_| (StatusCode::UNPROCESSABLE_ENTITY, "not a valid task"))?;

    if spec.job_id.is_empty() || spec.job_id.len() > MAX_NAME || spec.job_id.contains('\0') {
        return Err((StatusCode::BAD_REQUEST, "bad job id"));
    }

    if !spec.input_names.iter().all(|name| good_name(name)) {
        return Err((StatusCode::BAD_REQUEST, "bad input name"));
    }

    let task_id = app.lock().create_task(&caller.cluster, spec, body.len() as u64)?;

    app.journal.saved().await?;

    Ok(Json(NewTaskResponse { task_id }))
}

/// Runs work whose time grows with a body. A large one goes away from the threads that serve requests.
async fn digesting<T: Send + 'static>(body: &Bytes, work: impl FnOnce() -> T + Send + 'static) -> Result<T, Denied> {
    if body.len() <= INLINE_DIGEST {
        return Ok(work());
    }

    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "the upload could not be read"))
}

async fn digest(body: &Bytes) -> Result<String, Denied> {
    let bytes = body.clone();

    digesting(body, move || hex::encode(Sha256::digest(&bytes))).await
}

fn good_name(name: &str) -> bool {
    safe_name(name) && name.len() <= MAX_NAME && !name.contains('\0')
}

async fn put_input(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let task = store.get(&caller.cluster).and_then(|cluster| cluster.tasks.get(&id)).ok_or(NO_TASK)?;

        if !matches!(task.status, Status::Staging) {
            return Err((StatusCode::CONFLICT, "the task no longer takes inputs"));
        }

        if !task.spec.input_names.contains(&name) {
            return Err((StatusCode::BAD_REQUEST, "the task does not declare this input"));
        }

        store.make_room(&caller.cluster, file_size(&name, &body))?;

        let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;
        cluster.record_file(id, "in", &name, &body);

        let task = cluster.tasks.get_mut(&id).ok_or(NO_TASK)?;
        task.inputs.insert(name, body);
        cluster.recount();
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

async fn get_input(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
) -> Result<Bytes, Denied> {
    let store = app.lock();
    let cluster = store.get(&caller.cluster).ok_or(NO_TASK)?;
    let task = cluster.tasks.get(&id).ok_or(NO_TASK)?;

    if caller.key.as_deref().is_some_and(|key| !cluster.leased_to(task, key)) {
        return Err(NO_TASK);
    }

    task.inputs.get(&name).cloned().ok_or((StatusCode::NOT_FOUND, "no such input"))
}

async fn ready(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;
        let task = cluster.tasks.get_mut(&id).ok_or(NO_TASK)?;

        if !matches!(task.status, Status::Staging) {
            return Err((StatusCode::CONFLICT, "the task was already sent"));
        }

        if !task.spec.input_names.iter().all(|name| task.inputs.contains_key(name)) {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "an input is missing"));
        }

        task.log("queued", None);
        task.set(Status::Pending);
        cluster.record_task(id);
        cluster.notify.notify_waiters();
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

async fn release(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;

        if !cluster.tasks.contains_key(&id) {
            return Err(NO_TASK);
        }

        if !cluster.free(id) {
            return Err((StatusCode::CONFLICT, "the task is not in quarantine"));
        }
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
struct PauseQuery {
    agent_id: String,
    paused: bool,
}

async fn pause(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<PauseQuery>,
) -> Result<StatusCode, Denied> {
    let mut store = app.lock();

    let agent = store
        .get_mut(&caller.cluster)
        .filter(|cluster| cluster.owns(caller.key.as_deref(), &query.agent_id))
        .and_then(|cluster| cluster.agents.get_mut(&query.agent_id))
        .ok_or(NO_AGENT)?;

    agent.paused = query.paused;

    if query.paused {
        agent.last_seen = Instant::now();
    }

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
struct NextQuery {
    agent_id: String,
    wait: Option<u64>,
}

async fn next_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<NextQuery>,
) -> Response {
    let deadline = Instant::now() + Duration::from_secs(query.wait.unwrap_or(25).min(50));

    let notify = {
        let mut store = app.lock();

        let cluster = store
            .get_mut(&caller.cluster)
            .filter(|cluster| cluster.owns(caller.key.as_deref(), &query.agent_id));

        let Some(cluster) = cluster else {
            return NO_AGENT.into_response();
        };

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

            let cluster = store
                .get_mut(&caller.cluster)
                .filter(|cluster| cluster.owns(caller.key.as_deref(), &query.agent_id));

            let Some(cluster) = cluster else {
                return NO_AGENT.into_response();
            };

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
struct HeartbeatQuery {
    agent_id: String,
    attempt_id: u64,
}

async fn heartbeat(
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
struct OutputQuery {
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

async fn put_output(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
    Query(query): Query<OutputQuery>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    if !good_name(&name) {
        return Err((StatusCode::BAD_REQUEST, "bad output name"));
    }

    let key = caller.key.unwrap_or_default();

    let validated = app
        .lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.tasks.get(&id))
        .is_some_and(|task| task.spec.validate);

    let digest = if validated { Some(digest(&body).await?) } else { None };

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
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

async fn task_detail(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<Json<TaskDetail>, Denied> {
    app.lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.task_detail(id))
        .map(Json)
        .ok_or(NO_TASK)
}

async fn get_output(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((id, name)): Path<(u64, String)>,
) -> Result<Bytes, Denied> {
    app.lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.tasks.get(&id))
        .and_then(|task| task.outputs.get(&name).cloned())
        .ok_or((StatusCode::NOT_FOUND, "no such output"))
}

#[derive(Deserialize)]
struct LogQuery {
    agent_id: String,
    attempt_id: u64,
    offset: u64,
}

async fn append_log(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    Query(query): Query<LogQuery>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    let mut store = app.lock();
    let cluster = store.get(&caller.cluster).ok_or(NO_TASK)?;

    if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
        return Err(NOT_YOURS);
    }

    let task = cluster.tasks.get(&id).ok_or(NO_TASK)?;

    let leased = matches!(
        &task.status,
        Status::Leased { agent, attempt, .. } if *agent == query.agent_id && *attempt == query.attempt_id
    );

    if !leased {
        return Err(NOT_LEASED);
    }

    let growth = task.live.growth(body.len());

    store.make_room(&caller.cluster, growth)?;

    let cluster = store.get_mut(&caller.cluster).ok_or(NO_TASK)?;
    let task = cluster.tasks.get_mut(&id).ok_or(NO_TASK)?;

    task.live.append(query.offset, &body);
    cluster.recount();

    Ok(StatusCode::OK)
}

async fn get_log(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Result<Bytes, Denied> {
    let store = app.lock();
    let task = store.get(&caller.cluster).and_then(|cluster| cluster.tasks.get(&id)).ok_or(NO_TASK)?;

    Ok(match task.outputs.get(LOG_NAME) {
        Some(log) => log.clone(),
        None => Bytes::copy_from_slice(task.live.bytes()),
    })
}

fn text(value: &str) -> String {
    value.chars().filter(|letter| *letter != '\0').take(MAX_OUTCOME).collect()
}

async fn complete(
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
        store.advance(&caller.cluster);
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

async fn job(State(app): State<App>, Extension(caller): Extension<Caller>, Path(id): Path<String>) -> Json<JobInfo> {
    let store = app.lock();

    Json(match store.get(&caller.cluster) {
        Some(cluster) => cluster.job_info(&id),
        None => store::Cluster::default().job_info(&id),
    })
}

async fn jobs(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<Vec<JobInfo>> {
    let store = app.lock();

    let Some(cluster) = store.get(&caller.cluster) else {
        return Json(Vec::new());
    };

    let mut ids: Vec<&str> = Vec::new();

    for task in cluster.tasks.values().rev() {
        let id = task.spec.job_id.as_str();

        if !ids.contains(&id) {
            ids.push(id);
        }

        if ids.len() == RECENT_JOBS {
            break;
        }
    }

    Json(ids.into_iter().map(|id| cluster.job_info(id)).collect())
}

async fn history_jobs(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<JobQuery>,
) -> Json<JobPage> {
    let store = app.lock();

    Json(match store.get(&caller.cluster) {
        Some(cluster) => cluster.jobs.page(&query, |job, node| cluster.ran_on(job, node)),
        None => history::Jobs::default().page(&query, |_, _| false),
    })
}

async fn history_job(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<JobDetail>, Denied> {
    let store = app.lock();
    let job = store.get(&caller.cluster).and_then(|cluster| cluster.jobs.get(&id)).ok_or(NO_JOB)?;

    Ok(Json(JobDetail {
        job: job.summary(&id),
        now: history::millis(SystemTime::now()),
    }))
}

async fn history_tasks(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(job): Path<String>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<TaskPage>, Denied> {
    app.lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.task_page(&job, &query))
        .map(Json)
        .ok_or(NO_JOB)
}

async fn history_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((job, id)): Path<(String, u64)>,
) -> Result<Json<TaskInfo>, Denied> {
    app.lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.task_of(&job, id))
        .map(Json)
        .ok_or(NO_TASK)
}

async fn history_log(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((job, id)): Path<(String, u64)>,
    Query(query): Query<ChunkQuery>,
) -> Result<Json<LogChunk>, Denied> {
    let store = app.lock();
    let task = store
        .get(&caller.cluster)
        .and_then(|cluster| cluster.tasks.get(&id))
        .filter(|task| task.spec.job_id == job)
        .ok_or(NO_TASK)?;

    Ok(Json(match task.outputs.get(LOG_NAME) {
        Some(log) => history::chunk(log, 0, &query),
        None => history::chunk(task.live.bytes(), task.live.start(), &query),
    }))
}
