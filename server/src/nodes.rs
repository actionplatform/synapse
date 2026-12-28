use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use synapse_core::limits::Denied;
use synapse_core::nodes::{check_registration, Rules, NOT_YOURS, NO_AGENT};
use synapse_protocol::{
    ClusterInfo, NodeInfo, NodeLabels, NodeLimits, RegisterRequest, RegisterResponse, Usage, UsageResponse, GRPC_FEATURE,
};

use crate::auth::Caller;
use crate::App;

pub async fn cluster(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<ClusterInfo> {
    let slot = app.cluster(&caller.cluster);
    let store = slot.lock();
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
    check_registration(&mut request, !caller.join_token.is_empty())?;

    let key = caller.key.unwrap_or_default();

    let (agent_id, rules) = {
        let slot = app.cluster(&caller.cluster);
        let mut store = slot.lock();
        let mut rules = app.registry.rules(&caller.cluster, &key);

        rules.end_interrupted_installs();

        store.register(&caller.cluster, &key, request, rules)?
    };

    if rules != app.registry.rules(&caller.cluster, &key) {
        app.registry.rule(&caller.cluster, &key, |saved| *saved = rules.clone()).await?;
    }

    app.journal.saved().await?;

    tracing::info!("cluster {}: agent {agent_id} registered", &caller.cluster[..12]);

    Ok(Json(RegisterResponse {
        agent_id,
        limits: rules.limits,
        features: vec![GRPC_FEATURE.into()],
        max_upload_bytes: Some(app.limits.upload_bytes),
    }))
}

#[derive(Deserialize)]
pub struct NodesView {
    /// False to leave out the past samples of each node, most of the size of the list.
    history: Option<bool>,
}

pub async fn nodes(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(view): Query<NodesView>,
) -> Json<Vec<NodeInfo>> {
    let slot = app.cluster(&caller.cluster);
    let store = slot.lock();
    let owner = caller.application.is_none();

    let mut nodes = store.get(&caller.cluster).map(|cluster| cluster.nodes(app.limits.grace, owner)).unwrap_or_default();

    if view.history == Some(false) {
        nodes.iter_mut().for_each(|node| node.history.clear());
    }

    Json(nodes)
}

pub async fn revoke(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(prefix): Path<String>,
) -> Result<StatusCode, Denied> {
    let key = app.registry.revoke(&caller.cluster, &prefix).await?;

    app.cluster(&caller.cluster).lock().expel(&caller.cluster, &key);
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
        let slot = app.cluster(&caller.cluster);
        let mut store = slot.lock();
        let rules = app.registry.rules(&caller.cluster, &key);

        if let Some(cluster) = store.get_mut(&caller.cluster) {
            cluster.rule(&key, &rules);
        }
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

/// The agent that calls.
#[derive(Deserialize)]
pub struct AgentQuery {
    pub agent_id: String,
}

pub async fn report(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<AgentQuery>,
    Json(usage): Json<Usage>,
) -> Result<Json<UsageResponse>, Denied> {
    let slot = app.cluster(&caller.cluster);
    let mut store = slot.lock();
    let cluster = store.get_mut(&caller.cluster).ok_or(NOT_YOURS)?;

    cluster.report_usage(caller.key.as_deref(), &query.agent_id, usage).map(Json)
}

pub async fn relabel(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<AgentQuery>,
    Json(update): Json<NodeLabels>,
) -> Result<StatusCode, Denied> {
    app.cluster(&caller.cluster).lock().relabel(&caller.cluster, caller.key.as_deref(), &query.agent_id, update)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn leave(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<AgentQuery>,
) -> Result<StatusCode, Denied> {
    app.cluster(&caller.cluster).lock().leave(&caller.cluster, caller.key.as_deref(), &query.agent_id)?;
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
    let slot = app.cluster(&caller.cluster);
    let mut store = slot.lock();
    let cluster = store.get_mut(&caller.cluster).ok_or(NO_AGENT)?;

    cluster.set_paused(caller.key.as_deref(), &query.agent_id, query.paused)?;

    Ok(StatusCode::OK)
}
