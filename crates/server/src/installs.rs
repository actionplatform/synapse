use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use synapse_protocol::cluster::{valid_application_session, valid_session};
use synapse_protocol::identity::{create_nonce, now};
use synapse_protocol::tools::{entry_of, installable, Install, InstallReport, InstallState, NewInstall};

use crate::auth::{bearer, Caller};
use crate::limits::Denied;
use crate::nodes::rule;
use crate::{App, NO_AGENT};

const KEPT: usize = 5;
const LOG_CHARS: usize = 4096;
/// An installation that never ended stops blocking the next one after this long.
const GIVEN_UP_MS: u64 = 30 * 60 * 1000;

const UNKNOWN_TOOL: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "this tool is not in the catalog");
const NOT_CONNECTED: Denied = (StatusCode::NOT_FOUND, "no connected node has this key");
const NOT_ALLOWED: Denied = (StatusCode::CONFLICT, "this machine does not allow remote installation");
const NOT_HERE: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "Synapse cannot install this tool on the system of this machine");
const BUSY: Denied = (StatusCode::CONFLICT, "this machine is already installing a tool");

/// Keeps who asked, and hands the order to the agent with its next report.
pub async fn request(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(prefix): Path<String>,
    headers: HeaderMap,
    Json(wanted): Json<NewInstall>,
) -> Result<StatusCode, Denied> {
    let token = bearer(&headers).unwrap_or_default();

    let tool = entry_of(&wanted.tool).ok_or(UNKNOWN_TOOL)?.name;
    let asked_ms = now() * 1000;

    {
        let store = app.lock();
        let cluster = store.get(&caller.cluster).ok_or(NOT_CONNECTED)?;
        let agent =
            cluster.agents.values().find(|agent| !prefix.is_empty() && agent.key.starts_with(&prefix)).ok_or(NOT_CONNECTED)?;

        if !agent.request.remote_install {
            return Err(NOT_ALLOWED);
        }

        if !installable(&agent.request.os, tool) {
            return Err(NOT_HERE);
        }

        let busy = |install: &Install| !install.finished() && asked_ms.saturating_sub(install.requested_ms) < GIVEN_UP_MS;

        if agent.rules.installs.iter().any(busy) {
            return Err(BUSY);
        }
    }

    let who = match app.registry.owner(&caller.cluster) {
        Some(owner) if valid_application_session(token) => format!("an application signed in by the owner, {}", owner.email),
        Some(owner) if valid_session(token) => format!("the owner, {}", owner.email),
        _ => "the admin token".to_string(),
    };
    let requested_by = match caller.address {
        Some(address) => format!("{who}, from {address}"),
        None => who,
    };

    println!("cluster {}: {requested_by} asked to install {tool}", &caller.cluster[..12]);

    let install = Install {
        id: create_nonce(),
        tool: tool.into(),
        requested_by,
        requested_ms: asked_ms,
        ..Install::default()
    };

    rule(State(app), Extension(caller), Path(prefix), |rules| {
        rules.installs.push(install);

        let extra = rules.installs.len().saturating_sub(KEPT);
        rules.installs.drain(..extra);
    })
    .await
}

#[derive(Deserialize)]
pub struct ReportQuery {
    agent_id: String,
}

pub async fn report(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<ReportQuery>,
    Json(told): Json<InstallReport>,
) -> Result<StatusCode, Denied> {
    let key = {
        let store = app.lock();
        let cluster = store.get(&caller.cluster).ok_or(NO_AGENT)?;

        if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
            return Err(cluster.missing(&query.agent_id));
        }

        caller.key.clone().ok_or(NO_AGENT)?
    };
    let skip = told.log.chars().count().saturating_sub(LOG_CHARS);
    let log: String = told.log.chars().skip(skip).collect();

    rule(State(app), Extension(caller), Path(key), |rules| {
        let Some(install) = rules.installs.iter_mut().find(|install| install.id == told.id) else {
            return;
        };

        install.state = told.state;
        install.log = log;
        install.finished_ms = install.finished().then(|| now() * 1000).filter(|_| told.state != InstallState::Running);
    })
    .await
}
