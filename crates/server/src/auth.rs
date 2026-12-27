use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use synapse_protocol::cluster::{self, CLUSTER_HEADER};
use synapse_protocol::identity::{self, JOIN_HEADER, KEY_HEADER, NONCE_HEADER, SIGNATURE_HEADER, TIME_HEADER};

use crate::journal::{Change, Journal};
use crate::limits::{Denied, Limits, JSON_BYTES, REGISTER_BYTES, WORKFLOW_BYTES};
use crate::{address, App};

const CLUSTER_KEYS: usize = 500;
const TOTAL_KEYS: usize = 20_000;
const FORGET_KEY_SECS: u64 = 30 * 24 * 3600;
const REFRESH_KEY_SECS: u64 = 24 * 3600;
const DAY_SECS: u64 = 24 * 3600;
const ADDRESS_KEYS: usize = 500;
const READ_TIMEOUT: Duration = Duration::from_secs(900);
const READ_START: Duration = Duration::from_secs(30);
const READ_BYTES_PER_SEC: u64 = 32 << 10;
const DISCARD_TIMEOUT: Duration = Duration::from_secs(30);

const BAD_TOKEN: Denied = (StatusCode::UNAUTHORIZED, "not a valid cluster token");
const BAD_NODE: Denied = (StatusCode::UNAUTHORIZED, "this node is not admitted");
const OLD_NODE: Denied = (StatusCode::UNAUTHORIZED, "this agent is too old for the server: update it");

#[derive(Clone)]
pub struct Caller {
    pub cluster: String,
    pub key: Option<String>,
    pub join_token: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct Node {
    revoked: bool,
    #[serde(default)]
    drained: bool,
    seen: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct Nodes {
    #[serde(default)]
    clusters: BTreeMap<String, BTreeMap<String, Node>>,
}

impl Nodes {
    fn forget_old(&mut self, now: u64) {
        for nodes in self.clusters.values_mut() {
            nodes.retain(|_, node| now.saturating_sub(node.seen) < FORGET_KEY_SECS);
        }

        self.clusters.retain(|_, nodes| !nodes.is_empty());
    }
}

pub struct Registry {
    path: Option<PathBuf>,
    journal: Journal,
    nodes: Mutex<Nodes>,
    joins: Mutex<Joins>,
}

/// New keys per address since `since`.
#[derive(Default)]
struct Joins {
    since: u64,
    counts: HashMap<IpAddr, usize>,
}

impl Joins {
    fn full(&mut self, address: IpAddr, now: u64) -> bool {
        if now.saturating_sub(self.since) >= DAY_SECS {
            self.since = now;
            self.counts = HashMap::new();
        }

        self.counts.get(&address).is_some_and(|count| *count >= ADDRESS_KEYS)
    }
}

impl Registry {
    pub fn load(path: Option<PathBuf>) -> std::io::Result<Self> {
        let nodes = match &path {
            Some(path) if path.is_file() => serde_json::from_slice(&fs::read(path)?)?,
            _ => Nodes::default(),
        };

        Ok(Self {
            path,
            journal: Journal::default(),
            nodes: Mutex::new(nodes),
            joins: Mutex::default(),
        })
    }

    pub fn durable(journal: Journal) -> Self {
        Self {
            path: None,
            journal,
            nodes: Mutex::default(),
            joins: Mutex::default(),
        }
    }

    /// Takes the keys of a file into a database that has none, so revoked nodes stay out.
    pub fn import(&self, path: Option<PathBuf>) -> std::io::Result<()> {
        if !self.lock().clusters.is_empty() {
            return Ok(());
        }

        let saved = Self::load(path)?;

        for (cluster, nodes) in &saved.lock().clusters {
            for (key, node) in nodes {
                self.record(cluster, key, node);
            }
        }

        *self.lock() = saved.nodes.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());

        Ok(())
    }

    pub fn restore(&self, cluster: String, key: String, revoked: bool, drained: bool, seen: u64) {
        self.lock().clusters.entry(cluster).or_default().insert(key, Node { revoked, drained, seen });
    }

    fn record(&self, cluster: &str, key: &str, node: &Node) {
        self.journal.record(|| Change::Node {
            cluster: cluster.to_string(),
            key: key.to_string(),
            revoked: node.revoked,
            drained: node.drained,
            seen: node.seen,
        });
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Nodes> {
        self.nodes.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, nodes: &Nodes) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let next = path.with_extension("tmp");

        fs::write(&next, serde_json::to_vec(nodes)?)?;
        fs::rename(next, path)
    }

    fn revoked(&self, cluster: &str, key: &str) -> Option<bool> {
        self.lock().clusters.get(cluster)?.get(key).map(|node| node.revoked)
    }

    fn admit(&self, cluster: &str, key: &str, joining: bool, address: Option<IpAddr>) -> Result<(), Denied> {
        let mut nodes = self.lock();
        let now = identity::now();

        let node = if let Some(node) = nodes.clusters.get_mut(cluster).and_then(|keys| keys.get_mut(key)) {
            if node.revoked {
                return Err(BAD_NODE);
            }

            if now.saturating_sub(node.seen) < REFRESH_KEY_SECS {
                return Ok(());
            }

            node.seen = now;

            node.clone()
        } else {
            if !joining {
                return Err(BAD_NODE);
            }

            let mut joins = self.joins.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

            if address.is_some_and(|address| joins.full(address, now)) {
                return Err((StatusCode::TOO_MANY_REQUESTS, "too many new node keys from this address today"));
            }

            nodes.forget_old(now);
            self.journal.record(|| Change::ForgetNodes {
                before: now.saturating_sub(FORGET_KEY_SECS),
            });

            let known = nodes.clusters.get(cluster).map_or(0, BTreeMap::len);
            let total: usize = nodes.clusters.values().map(BTreeMap::len).sum();

            if known >= CLUSTER_KEYS || total >= TOTAL_KEYS {
                return Err((StatusCode::TOO_MANY_REQUESTS, "too many node keys"));
            }

            if let Some(address) = address {
                *joins.counts.entry(address).or_default() += 1;
            }

            let node = Node {
                revoked: false,
                drained: false,
                seen: now,
            };

            nodes.clusters.entry(cluster.to_string()).or_default().insert(key.to_string(), node.clone());

            node
        };

        self.record(cluster, key, &node);

        self.save(&nodes)
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "could not save the node registry"))
    }

    pub fn drained(&self, cluster: &str, key: &str) -> bool {
        self.lock().clusters.get(cluster).and_then(|keys| keys.get(key)).is_some_and(|node| node.drained)
    }

    pub fn revoke(&self, cluster: &str, prefix: &str) -> Result<String, Denied> {
        self.change(cluster, prefix, |node| {
            node.revoked = true;
            node.seen = identity::now();
        })
    }

    pub fn drain(&self, cluster: &str, prefix: &str, drained: bool) -> Result<String, Denied> {
        self.change(cluster, prefix, |node| node.drained = drained)
    }

    /// Changes the only node whose key starts with `prefix`, and returns its key.
    fn change(&self, cluster: &str, prefix: &str, edit: impl FnOnce(&mut Node)) -> Result<String, Denied> {
        let mut nodes = self.lock();
        let missing: Denied = (StatusCode::NOT_FOUND, "no single node has this key");
        let keys = nodes.clusters.get_mut(cluster).ok_or(missing)?;
        let matches: Vec<String> = keys.keys().filter(|key| key.starts_with(prefix)).cloned().collect();

        let [key] = matches.as_slice() else {
            return Err(missing);
        };

        let node = keys.get_mut(key).ok_or(missing)?;

        edit(node);
        self.record(cluster, key, node);

        self.save(&nodes)
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "could not save the node registry"))?;

        Ok(key.clone())
    }
}

fn segments(path: &str) -> Vec<&str> {
    path.trim_matches('/').split('/').collect()
}

fn agent_only(method: &Method, path: &str) -> bool {
    match segments(path).as_slice() {
        ["v1", "agents", "register" | "usage" | "pause"] => method == Method::POST,
        ["v1", "tasks", "next"] => method == Method::GET,
        ["v1", "tasks", _, "outputs", _] => method == Method::PUT,
        ["v1", "tasks", _, "heartbeat" | "complete" | "log"] => method == Method::POST,
        _ => false,
    }
}

fn agent_route(method: &Method, path: &str) -> bool {
    agent_only(method, path)
        || (method == Method::GET
            && matches!(
                segments(path).as_slice(),
                ["v1", "modules", _] | ["v1", "tasks", _, "inputs", _]
            ))
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn operator(parts: &Parts) -> Result<Caller, Denied> {
    let token = text(&parts.headers, header::AUTHORIZATION.as_str())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| cluster::valid_admin(token))
        .ok_or(BAD_TOKEN)?;

    if agent_only(&parts.method, parts.uri.path()) {
        return Err((StatusCode::FORBIDDEN, "only an agent can call this route"));
    }

    let join_token = cluster::join_token(token);

    Ok(Caller {
        cluster: cluster::id(&join_token),
        key: None,
        join_token,
    })
}

fn agent(app: &App, parts: &Parts) -> Result<Caller, Denied> {
    if !agent_route(&parts.method, parts.uri.path()) {
        return Err((StatusCode::FORBIDDEN, "an agent cannot call this route"));
    }

    let key = text(&parts.headers, KEY_HEADER).filter(|key| cluster::lower_hex(key)).ok_or(BAD_NODE)?;

    let join_token = text(&parts.headers, JOIN_HEADER)
        .filter(|token| cluster::valid_join(token) && parts.uri.path() == "/v1/agents/register")
        .unwrap_or_default();

    let cluster = match join_token {
        "" => text(&parts.headers, CLUSTER_HEADER).unwrap_or_default().to_string(),
        token => cluster::id(token),
    };

    match app.registry.revoked(&cluster, key) {
        Some(false) => {}
        None if !join_token.is_empty() => {}
        _ => return Err(BAD_NODE),
    }

    Ok(Caller {
        cluster,
        key: Some(key.to_string()),
        join_token: join_token.to_string(),
    })
}

fn old_signature_allowed(now: u64) -> Result<(), Denied> {
    (now < identity::OLD_SIGNATURE_UNTIL).then_some(()).ok_or(OLD_NODE)
}

/// The names the caller may have signed: the configured ones or, without them, the one it asked for.
fn hosts(app: &App, parts: &Parts) -> Vec<String> {
    if app.hosts.is_empty() {
        return text(&parts.headers, header::HOST.as_str()).map(str::to_ascii_lowercase).into_iter().collect();
    }

    app.hosts.clone()
}

fn check_signature(app: &App, parts: &Parts, cluster: &str, key: &str, body: &[u8]) -> Result<(), Denied> {
    let signature = text(&parts.headers, SIGNATURE_HEADER).unwrap_or_default();
    let time = text(&parts.headers, TIME_HEADER).and_then(|value| value.parse().ok()).unwrap_or(0);
    let target = parts.uri.path_and_query().map_or("/", |target| target.as_str());

    let Some(nonce) = text(&parts.headers, NONCE_HEADER) else {
        old_signature_allowed(identity::now())?;

        let message = identity::old_message(parts.method.as_str(), target, time, body);

        return identity::verify(key, signature, time, &message).then_some(()).ok_or(BAD_NODE);
    };

    let valid = identity::valid_nonce(nonce)
        && hosts(app, parts).iter().any(|host| {
            let message = identity::message(&identity::Request {
                host,
                cluster,
                method: parts.method.as_str(),
                target,
                time,
                nonce,
                body,
            });

            identity::verify(key, signature, time, &message)
        });

    if !valid {
        return Err(BAD_NODE);
    }

    app.nonces.accept(key, nonce, time)
}

fn body_limit(limits: &Limits, parts: &Parts) -> u64 {
    match (&parts.method, parts.uri.path()) {
        (&Method::GET, _) => 0,
        (&Method::PUT, _) => limits.upload_bytes,
        (_, "/v1/agents/register") => REGISTER_BYTES,
        (_, "/v1/workflows") => WORKFLOW_BYTES,
        _ => JSON_BYTES,
    }
}

/// Reads a refused body without keeping it, so the client gets the answer and not a closed connection.
async fn discard(mut body: Body, mut left: u64) {
    let read = async {
        while let Some(Ok(frame)) = body.frame().await {
            left = left.saturating_sub(frame.data_ref().map_or(0, |data| data.len() as u64));

            if left == 0 {
                break;
            }
        }
    };

    let _ = tokio::time::timeout(DISCARD_TIMEOUT, read).await;
}

/// A body must keep arriving: a slow client gives its room back long before the longest upload ends.
fn read_timeout(size: u64) -> Duration {
    (READ_START + Duration::from_secs(size / READ_BYTES_PER_SEC)).min(READ_TIMEOUT)
}

/// Joins the body in one buffer, so that many small pieces take no more memory than their bytes.
async fn receive(mut body: Body, size: u64) -> Option<Bytes> {
    let mut received = Vec::new();

    while let Some(frame) = body.frame().await {
        let Ok(data) = frame.ok()?.into_data() else {
            continue;
        };

        if (received.len() + data.len()) as u64 > size {
            return None;
        }

        received.extend_from_slice(&data);
    }

    received.shrink_to_fit();

    Some(received.into())
}

async fn admit(app: &App, mut parts: Parts, body: Body, next: Next) -> Result<Response, Denied> {
    let caller = if parts.headers.contains_key(KEY_HEADER) {
        agent(app, &parts)
    } else {
        operator(&parts)
    };

    let node = caller.as_ref().is_ok_and(|caller| caller.key.is_some() && caller.join_token.is_empty());
    let address = address::of(&parts, &app.limits.dashboards);

    if let Err(denied) = app.rates.address(address, node) {
        discard(body, body_limit(&app.limits, &parts)).await;

        return Err(denied);
    }

    let caller = caller?;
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

    let _reservation = match app.uploads.reserve(&app.limits, &caller.cluster, address, size) {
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
        check_signature(app, &parts, &caller.cluster, key, &body)?;
        app.registry.admit(&caller.cluster, key, !caller.join_token.is_empty(), address)?;
    }

    app.rates.cluster(&caller.cluster, node)?;
    parts.extensions.insert(caller);

    Ok(next.run(Request::from_parts(parts, Body::from(body))).await)
}

pub async fn auth(State(app): State<App>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();

    admit(&app, parts, body, next).await.unwrap_or_else(IntoResponse::into_response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_keeps_revocations_per_cluster_across_restarts() {
        let path = std::env::temp_dir().join(format!("synapse-nodes-{}.json", std::process::id()));
        let key = "ab".repeat(32);

        let registry = Registry::load(Some(path.clone())).unwrap();
        registry.admit("one", &key, true, None).unwrap();
        registry.admit("two", &key, true, None).unwrap();
        registry.revoke("one", "abab").unwrap();

        let registry = Registry::load(Some(path.clone())).unwrap();

        assert!(registry.admit("one", &key, true, None).is_err());
        assert!(registry.admit("two", &key, false, None).is_ok());
        assert!(registry.admit("three", &key, false, None).is_err());

        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_drained_node_stays_drained_across_restarts() {
        let path = std::env::temp_dir().join(format!("synapse-drained-{}.json", std::process::id()));
        let registry = Registry::load(Some(path.clone())).unwrap();

        registry.admit("one", "abc", true, None).unwrap();
        registry.drain("one", "ab", true).unwrap();

        let registry = Registry::load(Some(path.clone())).unwrap();

        assert!(registry.drained("one", "abc"));
        assert!(registry.admit("one", "abc", false, None).is_ok());

        registry.drain("one", "ab", false).unwrap();

        assert!(!registry.drained("one", "abc"));
        assert!(registry.drain("two", "ab", true).is_err());

        fs::remove_file(path).unwrap();
    }

    #[test]
    fn registry_ignores_the_format_without_clusters() {
        let path = std::env::temp_dir().join(format!("synapse-old-nodes-{}.json", std::process::id()));
        fs::write(&path, r#"{"abc":{"revoked":false}}"#).unwrap();

        let registry = Registry::load(Some(path.clone())).unwrap();

        assert!(registry.admit("one", "abc", false, None).is_err());

        fs::remove_file(path).unwrap();
    }

    #[test]
    fn one_address_cannot_fill_the_registry() {
        let registry = Registry::load(None).unwrap();
        let join = |number: usize, last| {
            registry.admit(&format!("cluster-{number}"), "key", true, Some(IpAddr::from([1, 1, 1, last])))
        };

        for number in 0..ADDRESS_KEYS {
            join(number, 1).unwrap();
        }

        assert!(join(ADDRESS_KEYS, 1).is_err());
        assert!(join(0, 1).is_ok());
        assert!(join(ADDRESS_KEYS, 2).is_ok());
    }

    #[test]
    fn the_old_signature_has_a_last_day() {
        assert!(old_signature_allowed(identity::OLD_SIGNATURE_UNTIL - 1).is_ok());
        assert_eq!(old_signature_allowed(identity::OLD_SIGNATURE_UNTIL), Err(OLD_NODE));
    }

    #[test]
    fn a_body_has_the_time_its_size_needs() {
        assert_eq!(read_timeout(0), READ_START);
        assert_eq!(read_timeout(1 << 20), READ_START + Duration::from_secs(32));
        assert_eq!(read_timeout(1 << 30), READ_TIMEOUT);
    }
}
