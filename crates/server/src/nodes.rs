use std::time::Instant;

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use synapse_protocol::identity::{now, valid_device};
use synapse_protocol::tools::{installable, InstallState, Tool, CATALOG};
use synapse_protocol::{
    incompatible, ClusterInfo, NodeInfo, NodeLabels, NodeLimits, RegisterRequest, RegisterResponse, GRPC_FEATURE, LEASE_SECS,
};

use crate::auth::Caller;
use crate::limits::Denied;
use crate::placement::{Rules, ONLINE};
use crate::store::FORGET_PAUSED;
use crate::{App, MAX_NAME, NO_AGENT};

const GONE_SECS: u64 = 30;
const MAX_LABELS: usize = 100;
const TOO_LONG: Denied = (StatusCode::BAD_REQUEST, "the name or the labels of the node are too long");

pub async fn cluster(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<ClusterInfo> {
    let store = app.lock();
    let kept = store.get(&caller.cluster);
    let (nodes, bytes) = kept.map_or((0, 0), |cluster| (cluster.agents.len(), cluster.bytes));

    Json(ClusterInfo {
        id: caller.cluster.chars().take(12).collect(),
        email: app.registry.owner(&caller.cluster).filter(|_| caller.application.is_none()).map(|owner| owner.email),
        join_token: caller.join_token,
        nodes,
        max_nodes: app.limits.cluster_nodes,
        storage_bytes: bytes,
        max_storage_bytes: app.limits.cluster_bytes,
        max_upload_bytes: app.limits.upload_bytes,
        retention_secs: app.limits.retention.as_secs(),
        application: caller.application.and_then(|name| kept?.describe_application(&name)),
    })
}

pub async fn register(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Json(mut request): Json<RegisterRequest>,
) -> Result<Json<RegisterResponse>, Denied> {
    if let Some(reason) = incompatible(request.protocol) {
        return Err((StatusCode::UPGRADE_REQUIRED, reason));
    }

    let texts = [&request.name, &request.os, &request.arch];

    let names = request.labels.iter().chain(&request.taints);

    if names.clone().count() > MAX_LABELS || texts.into_iter().chain(names).any(|text| text.len() > MAX_NAME) {
        return Err(TOO_LONG);
    }

    check_tools(&request.tools)?;

    let key = caller.key.unwrap_or_default();
    let trusted = !caller.join_token.is_empty();

    request.device = request.device.filter(|device| trusted && valid_device(device));

    let (agent_id, rules) = {
        let mut store = app.lock();
        let mut rules = app.registry.rules(&caller.cluster, &key);

        for install in rules.installs.iter_mut().filter(|install| install.state == InstallState::Running) {
            install.state = InstallState::Failed;
            install.log.push_str("\nthe agent started again before it told the end");
            install.finished_ms = Some(now() * 1000);
        }

        store.register(&caller.cluster, &key, request, rules)?
    };

    if rules != app.registry.rules(&caller.cluster, &key) {
        app.registry.rule(&caller.cluster, &key, |saved| *saved = rules.clone()).await?;
    }

    app.journal.saved().await?;

    println!("cluster {}: agent {agent_id} registered", &caller.cluster[..12]);

    Ok(Json(RegisterResponse {
        agent_id,
        limits: rules.limits,
        features: vec![GRPC_FEATURE.into()],
    }))
}

fn check_tools(tools: &[Tool]) -> Result<(), Denied> {
    let long = |tool: &Tool| tool.name.len() > MAX_NAME || tool.version.len() > MAX_NAME;

    if tools.len() > MAX_LABELS || tools.iter().any(long) {
        return Err(TOO_LONG);
    }

    Ok(())
}

pub async fn nodes(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<Vec<NodeInfo>> {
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
                containers_only: agent.request.containers_only,
                drained: agent.rules.drained,
                limits: agent.rules.limits.clone(),
                reputation: cluster.reputation(&agent.key),
                usage,
                history,
                tools: agent.request.tools.clone(),
                remote_install: agent.request.remote_install,
                installable: CATALOG
                    .iter()
                    .filter(|entry| agent.request.remote_install && installable(&agent.request.os, entry.name))
                    .filter(|entry| agent.request.tools.iter().all(|tool| tool.name != entry.name))
                    .map(|entry| entry.name.to_string())
                    .collect(),
                installs: match caller.application {
                    Some(_) => Vec::new(),
                    None => agent.rules.installs.clone(),
                },
            }
        })
        .collect();

    list.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));

    Json(list)
}

pub async fn revoke(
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

pub async fn drain(state: State<App>, caller: Extension<Caller>, key: Path<String>) -> Result<StatusCode, Denied> {
    rule(state, caller, key, |rules| rules.drained = true).await
}

pub async fn resume(state: State<App>, caller: Extension<Caller>, key: Path<String>) -> Result<StatusCode, Denied> {
    rule(state, caller, key, |rules| rules.drained = false).await
}

pub async fn limit(
    state: State<App>,
    caller: Extension<Caller>,
    key: Path<String>,
    Json(limits): Json<NodeLimits>,
) -> Result<StatusCode, Denied> {
    if let Some(reason) = limits.invalid() {
        return Err((StatusCode::BAD_REQUEST, reason));
    }

    rule(state, caller, key, |rules| rules.limits = limits).await
}

pub async fn rule(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(prefix): Path<String>,
    edit: impl FnOnce(&mut Rules),
) -> Result<StatusCode, Denied> {
    let key = app.registry.rule(&caller.cluster, &prefix, edit).await?;

    {
        let mut store = app.lock();
        let rules = app.registry.rules(&caller.cluster, &key);

        if let Some(cluster) = store.get_mut(&caller.cluster) {
            cluster.rule(&key, &rules);
        }
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
pub struct LabelsQuery {
    agent_id: String,
}

/// Changes the labels of a node in place, so that it keeps its id and its tasks.
pub async fn relabel(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<LabelsQuery>,
    Json(update): Json<NodeLabels>,
) -> Result<StatusCode, Denied> {
    check_tools(&update.tools)?;

    {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

        if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
            return Err(cluster.missing(&query.agent_id));
        }

        let agent = cluster.agents.get_mut(&query.agent_id).ok_or(NO_AGENT)?;
        let count = update.labels.len() + agent.request.taints.len();

        if count > MAX_LABELS || update.labels.iter().any(|label| label.len() > MAX_NAME) {
            return Err(TOO_LONG);
        }

        agent.request.labels = update.labels;
        agent.request.tools = update.tools;
        agent.request.remote_install = update.remote_install;
        cluster.notify.notify_waiters();
        store.advance(&caller.cluster);
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
pub struct LeaveQuery {
    agent_id: String,
}

pub async fn leave(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<LeaveQuery>,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

        if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
            return Err(cluster.missing(&query.agent_id));
        }

        cluster.part(&query.agent_id, "the node left", app.limits.retry_delay);
        store.advance(&caller.cluster);
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
pub struct PauseQuery {
    agent_id: String,
    paused: bool,
}

pub async fn pause(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<PauseQuery>,
) -> Result<StatusCode, Denied> {
    let mut store = app.lock();

    let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

    if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
        return Err(cluster.missing(&query.agent_id));
    }

    let agent = cluster.agents.get_mut(&query.agent_id).ok_or(NO_AGENT)?;

    agent.paused = query.paused;

    if query.paused {
        agent.last_seen = Instant::now();
    }

    Ok(StatusCode::OK)
}
