mod applications;
mod body;
mod signature;
#[cfg(test)]
mod tests;

use std::net::IpAddr;
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use synapse_core::accounts::{digest, BAD_NODE, REVOKED};
use synapse_core::jobs::Wanted;
use synapse_core::limits::{Denied, Limits};
use synapse_protocol::cluster::{self, CLUSTER_HEADER};
use synapse_protocol::identity::{self, JOIN_HEADER, KEY_HEADER, NONCE_HEADER};

use crate::digest::{digesting, BodyDigest};
use crate::{address, compression, history, App};
use body::{body_limit, discard, receive, READ_START, REGISTER_BYTES};
use signature::check_signature;

pub use body::{discard_brief, read_timeout};

const BAD_TOKEN: Denied = (StatusCode::UNAUTHORIZED, "not a valid cluster token");
const NO_CLUSTER: Denied = (StatusCode::UNAUTHORIZED, "this server has no cluster with this token: create one with an email");
const ENDED: Denied = (StatusCode::UNAUTHORIZED, "the session ended: sign in again");
const NO_KEY: Denied = (StatusCode::UNAUTHORIZED, "this application key was revoked or never existed");
pub const MOVED: Denied = (StatusCode::SERVICE_UNAVAILABLE, "this cluster moved to another server, try again");
const OWNER_ONLY: Denied = (StatusCode::FORBIDDEN, "only the owner manages the keys of applications");

#[derive(Clone)]
pub struct Caller {
    pub cluster: String,
    pub key: Option<String>,
    pub join_token: String,
    pub address: Option<IpAddr>,
    /// The application whose key the caller sent.
    pub application: Option<String>,
}

/// Refuses to answer for a cluster that another server may have.
fn placed(app: &App, caller: Caller) -> Result<Caller, Denied> {
    app.holds(&caller.cluster).then_some(caller).ok_or(MOVED)
}

fn segments(path: &str) -> Vec<&str> {
    path.trim_matches('/').split('/').collect()
}

fn agent_only(method: &Method, path: &str) -> bool {
    match segments(path).as_slice() {
        ["v1", "agents", "register" | "usage" | "pause" | "leave" | "labels" | "install"] => method == Method::POST,
        ["v1", "tasks", "next"] => method == Method::GET,
        ["v1", "tasks", _, "outputs", _] => method == Method::PUT,
        ["v1", "tasks", _, "heartbeat" | "complete" | "log"] => method == Method::POST,
        _ => false,
    }
}

fn agent_route(method: &Method, path: &str) -> bool {
    agent_only(method, path)
        || (method == Method::POST && matches!(segments(path).as_slice(), ["v1", "projects", _, "files"]))
        || (method == Method::GET && matches!(segments(path).as_slice(), ["v1", "modules", _] | ["v1", "tasks", _, "inputs", _]))
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    text(headers, header::AUTHORIZATION.as_str())?.strip_prefix("Bearer ")
}

/// Brings back the task that a request of an application names, so the check sees whose it is.
async fn recall_named(app: &App, parts: &Parts) -> Result<(), Denied> {
    let path = segments(parts.uri.path());
    let key = bearer(&parts.headers).filter(|token| cluster::valid_key(token));

    let (Some(key), ["v1", "tasks", id, ..]) = (key, path.as_slice()) else {
        return Ok(());
    };

    let found = app.clusters.application_of(&digest(key)).zip(id.parse().ok());

    match found {
        Some(((cluster, _), id)) => history::recall(app, &cluster, Wanted::Task(id)).await,
        None => Ok(()),
    }
}

fn application(app: &App, parts: &Parts, key: &str) -> Result<Caller, Denied> {
    let digest = digest(key);
    let (cluster, _) = app.clusters.application_of(&digest).ok_or(NO_KEY)?;
    let slot = app.cluster(&cluster);
    let store = slot.lock();
    let (_, name) = store.application_of(&digest).ok_or(NO_KEY)?;

    applications::check(store.get(&cluster), &name, parts)?;

    Ok(Caller {
        cluster,
        key: None,
        join_token: String::new(),
        address: None,
        application: Some(name),
    })
}

fn operator(app: &App, parts: &Parts) -> Result<Caller, Denied> {
    let token = bearer(&parts.headers).ok_or(BAD_TOKEN)?;

    if cluster::valid_key(token) {
        return application(app, parts, token);
    }

    if !cluster::valid_admin(token) && !cluster::valid_session(token) {
        return Err(BAD_TOKEN);
    }

    if cluster::valid_application_session(token) && segments(parts.uri.path()).starts_with(&["v1", "applications"]) {
        return Err(OWNER_ONLY);
    }

    if agent_only(&parts.method, parts.uri.path()) {
        return Err((StatusCode::FORBIDDEN, "only an agent can call this route"));
    }

    if cluster::valid_session(token) {
        let (cluster, join_token) = app.registry.session(token).ok_or(ENDED)?;

        return Ok(Caller {
            cluster,
            key: None,
            join_token,
            address: None,
            application: None,
        });
    }

    let join_token = cluster::join_token(token);
    let cluster = cluster::id(&join_token);
    let creating = parts.method == Method::POST && parts.uri.path() == "/v1/cluster";

    if !creating && !app.registry.exists(&cluster) {
        return Err(NO_CLUSTER);
    }

    Ok(Caller {
        cluster,
        key: None,
        join_token,
        address: None,
        application: None,
    })
}

fn agent(app: &App, parts: &Parts) -> Result<Caller, Denied> {
    if !agent_route(&parts.method, parts.uri.path()) {
        return Err((StatusCode::FORBIDDEN, "an agent cannot call this route"));
    }

    node(app, parts)
}

const CLIENT_PATIENCE: Duration = Duration::from_secs(30);
/// Longer than the writer waits for a database that is gone.
pub const NODE_PATIENCE: Duration = Duration::from_secs(75);

/// The bytes of changes that may wait for the database before new work waits too.
pub fn waiting_limit(limits: &Limits) -> u64 {
    limits.inflight_bytes.max(limits.upload_bytes)
}

/// Whether a request goes on while changes wait: it only names what it asks for, or tells about a task that runs.
fn goes_on(parts: &Parts) -> bool {
    let path = parts.uri.path();

    path == "/v1/files/missing"
        || path.starts_with("/v1/projects/")
        || (parts.method == Method::POST && path.starts_with("/v1/tasks/"))
}

fn join_token(parts: &Parts) -> &str {
    text(&parts.headers, JOIN_HEADER)
        .filter(|token| cluster::valid_join(token) && parts.uri.path() == "/v1/agents/register")
        .unwrap_or_default()
}

/// The cluster that a node says it belongs to.
pub fn named_cluster(parts: &Parts) -> String {
    match join_token(parts) {
        "" => text(&parts.headers, CLUSTER_HEADER).unwrap_or_default().to_string(),
        token => cluster::id(token),
    }
}

fn node(app: &App, parts: &Parts) -> Result<Caller, Denied> {
    let key = text(&parts.headers, KEY_HEADER).filter(|key| cluster::lower_hex(key)).ok_or(BAD_NODE)?;
    let join_token = join_token(parts);
    let cluster = named_cluster(parts);

    match app.registry.revoked(&cluster, key) {
        Some(false) => {}
        Some(true) => return Err(REVOKED),
        None if !join_token.is_empty() && app.registry.exists(&cluster) => {}
        None if !join_token.is_empty() => return Err(NO_CLUSTER),
        None => return Err(BAD_NODE),
    }

    Ok(Caller {
        cluster,
        key: Some(key.to_string()),
        join_token: join_token.to_string(),
        address: None,
        application: None,
    })
}

/// Counts a request before its token or key is looked up. A node that its cluster knows may go on with the reserve.
fn count(app: &App, parts: &Parts, address: Option<IpAddr>) -> Result<(), Denied> {
    let peer = address::peer(parts);

    app.rates.address(address, peer, false).or_else(|denied| {
        let known = parts.headers.contains_key(KEY_HEADER) && node(app, parts).is_ok_and(|caller| caller.join_token.is_empty());

        if known {
            app.rates.address(address, peer, true)
        } else {
            Err(denied)
        }
    })
}

async fn admit(app: &App, mut parts: Parts, body: Body, next: Next) -> Result<Response, Denied> {
    let address = address::of(&parts, &app.limits.dashboards);

    if let Err(denied) = count(app, &parts, address) {
        discard_brief(body).await;

        return Err(denied);
    }

    let caller = match parts.headers.contains_key(KEY_HEADER) {
        true => agent(app, &parts)?,
        false => {
            recall_named(app, &parts).await?;

            operator(app, &parts)?
        }
    };
    let caller = placed(app, caller)?;
    let signed = caller.key.is_some();
    let node = signed && caller.join_token.is_empty();
    let too_large: Denied = (StatusCode::PAYLOAD_TOO_LARGE, "the request body is too large");
    let limit = body_limit(&app.limits, &parts);

    let size = match text(&parts.headers, header::CONTENT_LENGTH.as_str()) {
        Some(value) => value.parse().map_err(|_| (StatusCode::BAD_REQUEST, "bad content length"))?,
        None => body.size_hint().exact().unwrap_or(limit),
    };

    if size > limit {
        discard(body, (limit + app.limits.upload_bytes) * 2).await;

        return Err(too_large);
    }

    if size > 0 && !goes_on(&parts) {
        let patience = if node { NODE_PATIENCE } else { CLIENT_PATIENCE };

        if let Err(denied) = app.journal.room(waiting_limit(&app.limits), patience).await {
            discard(body, size).await;

            return Err(denied);
        }
    }

    let mut reservation = match app.uploads.reserve(&app.limits, &caller.cluster, address, size) {
        Ok(reservation) => reservation,
        Err(denied) => {
            discard(body, size).await;

            return Err(denied);
        }
    };

    let body = tokio::time::timeout(read_timeout(size), receive(body, size))
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "the upload took too long"))?
        .ok_or(too_large)?;

    if let Some(key) = &caller.key {
        let (shared, cluster, signer, signed) = (app.clone(), caller.cluster.clone(), key.clone(), body.clone());

        let (checked, returned) = digesting(&body, move || {
            let digest = identity::digest(&signed);

            (check_signature(&shared, &parts, &cluster, &signer, &digest).map(|()| digest), parts)
        })
        .await?;

        parts = returned;
        parts.extensions.insert(BodyDigest(checked?));
        app.registry.admit(&caller.cluster, key, !caller.join_token.is_empty(), address).await?;
    }

    let body = if compression::compressed(&parts) {
        let packed = body.clone();
        let plain = digesting(&body, move || compression::inflate(&packed, limit)).await??;

        drop(reservation);
        reservation = app.uploads.reserve(&app.limits, &caller.cluster, address, plain.len() as u64)?;

        parts.headers.remove(header::CONTENT_ENCODING);
        parts.headers.remove(header::CONTENT_LENGTH);
        parts.extensions.remove::<BodyDigest>();

        plain
    } else {
        body
    };

    app.rates.cluster(&caller.cluster, node)?;
    parts.extensions.insert(Caller { address, ..caller });

    let response = next.run(Request::from_parts(parts, Body::from(body))).await;

    drop(reservation);

    if signed && app.may_repeat(response.status()) {
        return Err(MOVED);
    }

    Ok(response)
}

/// The key and the nonce of a call, which sign its frames too.
#[derive(Clone)]
pub struct Signed {
    pub key: String,
    pub nonce: String,
}

/// Admits a call of an agent whose body comes in signed frames.
pub async fn admit_stream(app: &App, mut parts: Parts) -> Result<Parts, Denied> {
    let address = address::of(&parts, &app.limits.dashboards);

    count(app, &parts, address)?;

    let caller = Caller {
        address,
        ..placed(app, node(app, &parts)?)?
    };
    let key = caller.key.clone().ok_or(BAD_NODE)?;
    let nonce = text(&parts.headers, NONCE_HEADER).ok_or(BAD_NODE)?.to_string();

    check_signature(app, &parts, &caller.cluster, &key, &identity::digest(&[]))?;
    app.registry.admit(&caller.cluster, &key, false, address).await?;
    app.rates.cluster(&caller.cluster, true)?;

    parts.extensions.insert(caller);
    parts.extensions.insert(Signed { key, nonce });

    Ok(parts)
}

/// Whether the node of a long call may still go on.
pub fn still_admitted(app: &App, caller: &Caller) -> Result<(), Denied> {
    match app.registry.revoked(&caller.cluster, caller.key.as_deref().unwrap_or_default()) {
        Some(false) => Ok(()),
        Some(true) => Err(REVOKED),
        None => Err(BAD_NODE),
    }
}

pub async fn auth(State(app): State<App>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();

    compression::advertise(admit(&app, parts, body, next).await.unwrap_or_else(IntoResponse::into_response))
}

/// The public address of a caller that brings no token.
#[derive(Clone)]
pub struct Visitor(pub Option<IpAddr>);

/// Reads a body that is always small.
pub async fn receive_small(body: Body) -> Result<Bytes, Denied> {
    tokio::time::timeout(READ_START, receive(body, REGISTER_BYTES))
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "the request took too long"))?
        .ok_or((StatusCode::PAYLOAD_TOO_LARGE, "the request body is too large"))
}

async fn admit_visitor(app: &App, mut parts: Parts, body: Body, next: Next) -> Result<Response, Denied> {
    let address = address::of(&parts, &app.limits.dashboards);

    app.rates.address(address, address::peer(&parts), false)?;

    let body = receive_small(body).await?;

    parts.extensions.insert(Visitor(address));

    Ok(next.run(Request::from_parts(parts, Body::from(body))).await)
}

/// Lets anyone in, with the limits of an address.
pub async fn open(State(app): State<App>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();

    admit_visitor(&app, parts, body, next).await.unwrap_or_else(IntoResponse::into_response)
}
