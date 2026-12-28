use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use synapse_core::limits::Denied;
use synapse_core::nodes::{known_tool, NOT_CONNECTED, NO_AGENT};
use synapse_protocol::cluster::{valid_application_session, valid_session};
use synapse_protocol::tools::{InstallReport, NewInstall};

use crate::auth::{bearer, Caller};
use crate::nodes::{rule, AgentQuery};
use crate::App;

/// Keeps who asked, and hands the order to the agent with its next report.
pub async fn request(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(prefix): Path<String>,
    headers: HeaderMap,
    Json(wanted): Json<NewInstall>,
) -> Result<StatusCode, Denied> {
    let token = bearer(&headers).unwrap_or_default();
    let tool = known_tool(&wanted.tool)?;

    app.cluster(&caller.cluster).lock().get(&caller.cluster).ok_or(NOT_CONNECTED)?.may_install(&prefix, tool)?;

    let who = match app.registry.owner(&caller.cluster) {
        Some(owner) if valid_application_session(token) => format!("an application signed in by the owner, {}", owner.email),
        Some(owner) if valid_session(token) => format!("the owner, {}", owner.email),
        _ => "the admin token".to_string(),
    };
    let requested_by = match caller.address {
        Some(address) => format!("{who}, from {address}"),
        None => who,
    };

    tracing::info!("cluster {}: {requested_by} asked to install {tool}", &caller.cluster[..12]);

    rule(State(app), Extension(caller), Path(prefix), |rules| rules.ask(tool, requested_by)).await
}

pub async fn report(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<AgentQuery>,
    Json(told): Json<InstallReport>,
) -> Result<StatusCode, Denied> {
    app.cluster(&caller.cluster).lock().get(&caller.cluster).ok_or(NO_AGENT)?.known(caller.key.as_deref(), &query.agent_id)?;

    let key = caller.key.clone().ok_or(NO_AGENT)?;

    rule(State(app), Extension(caller), Path(key), |rules| rules.told(told)).await
}
