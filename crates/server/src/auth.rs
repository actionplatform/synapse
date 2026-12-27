use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use synapse_protocol::cluster::{self, CLUSTER_HEADER};
use synapse_protocol::identity::{self, JOIN_HEADER, KEY_HEADER, NONCE_HEADER, SIGNATURE_HEADER, TIME_HEADER};

use crate::journal::{Change, Journal};
use crate::limits::{Denied, Limits, JSON_BYTES, REGISTER_BYTES, WORKFLOW_BYTES};
use crate::{address, digesting, App};

const CLUSTER_KEYS: usize = 500;
const TOTAL_KEYS: usize = 20_000;
const FORGET_KEY_SECS: u64 = 30 * 24 * 3600;
const REFRESH_KEY_SECS: u64 = 24 * 3600;
const CLUSTER_SESSIONS: usize = 100;
const RECOVERY_SECS: u64 = 30 * 60;
const DAY_SECS: u64 = 24 * 3600;
const ADDRESS_KEYS: usize = 500;
const ADDRESS_CLUSTERS: usize = 100;
const TOTAL_CLUSTERS: usize = 20_000;
pub const SESSION_SECS: u64 = 7 * DAY_SECS;
const READ_TIMEOUT: Duration = Duration::from_secs(900);
const READ_START: Duration = Duration::from_secs(30);
const READ_BYTES_PER_SEC: u64 = 32 << 10;
const DISCARD_TIMEOUT: Duration = Duration::from_secs(30);

const BAD_TOKEN: Denied = (StatusCode::UNAUTHORIZED, "not a valid cluster token");
const NO_CLUSTER: Denied = (StatusCode::UNAUTHORIZED, "this server has no cluster with this token: create one with an email");
const ENDED: Denied = (StatusCode::UNAUTHORIZED, "the session ended: sign in again");
const BAD_NODE: Denied = (StatusCode::UNAUTHORIZED, "this node is not admitted");
pub const BAD_LOGIN: Denied = (StatusCode::UNAUTHORIZED, "wrong email or password");
pub const OWNED: Denied = (StatusCode::CONFLICT, "this cluster already has an owner");
const NOT_SAVED: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "could not save the cluster");
const KEY_NOT_SAVED: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "could not save the node registry");
const OLD_NODE: Denied = (StatusCode::UNAUTHORIZED, "this agent is too old for the server: update it");

#[derive(Clone)]
pub struct Caller {
    pub cluster: String,
    pub key: Option<String>,
    pub join_token: String,
    pub address: Option<IpAddr>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Node {
    revoked: bool,
    #[serde(default)]
    drained: bool,
    seen: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Owner {
    pub email: String,
    /// An argon2id hash.
    pub password: String,
    pub join_token: String,
}

#[derive(Serialize, Deserialize)]
struct Session {
    cluster: String,
    expires: u64,
}

fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

#[derive(Serialize, Deserialize, Default)]
struct Nodes {
    #[serde(default)]
    clusters: BTreeMap<String, BTreeMap<String, Node>>,
    /// Every cluster of the server and its owner. Clusters older than the owners have none.
    #[serde(default)]
    owners: BTreeMap<String, Option<Owner>>,
    /// The open sessions by the digest of their token.
    #[serde(default)]
    sessions: BTreeMap<String, Session>,
}

impl Nodes {
    fn adopt(&mut self) {
        for cluster in self.clusters.keys() {
            self.owners.entry(cluster.clone()).or_default();
        }
    }

    fn forget_old(&mut self, now: u64) {
        for nodes in self.clusters.values_mut() {
            nodes.retain(|_, node| now.saturating_sub(node.seen) < FORGET_KEY_SECS);
        }

        self.clusters.retain(|_, nodes| !nodes.is_empty());
    }
}

struct File {
    path: PathBuf,
    turn: Mutex<()>,
}

impl File {
    /// Writes what the registry holds when its turn comes, so the last file is never an older one.
    fn write(&self, nodes: &Mutex<Nodes>) -> std::io::Result<()> {
        let _turn = self.turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let bytes = serde_json::to_vec(&*nodes.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))?;
        let next = self.path.with_extension("tmp");

        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }

        write_private(&next, &bytes)?;

        fs::rename(next, &self.path)
    }
}

pub struct Registry {
    file: Option<Arc<File>>,
    journal: Journal,
    nodes: Arc<Mutex<Nodes>>,
    joins: Mutex<Daily>,
    creations: Mutex<Daily>,
    recoveries: Mutex<HashMap<String, Session>>,
}

/// What each address added since `since`.
#[derive(Default)]
struct Daily {
    since: u64,
    counts: HashMap<IpAddr, usize>,
}

impl Daily {
    fn full(&mut self, address: IpAddr, now: u64, limit: usize) -> bool {
        if now.saturating_sub(self.since) >= DAY_SECS {
            self.since = now;
            self.counts = HashMap::new();
        }

        self.counts.get(&address).is_some_and(|count| *count >= limit)
    }
}

impl Registry {
    pub fn load(path: Option<PathBuf>) -> std::io::Result<Self> {
        let mut nodes = match &path {
            Some(path) if path.is_file() => serde_json::from_slice(&fs::read(path)?)?,
            _ => Nodes::default(),
        };

        nodes.adopt();

        Ok(Self {
            file: path.map(|path| {
                Arc::new(File {
                    path,
                    turn: Mutex::default(),
                })
            }),
            journal: Journal::default(),
            nodes: Arc::new(Mutex::new(nodes)),
            joins: Mutex::default(),
            creations: Mutex::default(),
            recoveries: Mutex::default(),
        })
    }

    pub fn durable(journal: Journal) -> Self {
        Self {
            file: None,
            journal,
            nodes: Arc::default(),
            joins: Mutex::default(),
            creations: Mutex::default(),
            recoveries: Mutex::default(),
        }
    }

    /// Takes the clusters and the keys of a file into a database that has none, so revoked nodes stay out.
    pub fn import(&self, path: Option<PathBuf>) -> std::io::Result<()> {
        if !self.lock().owners.is_empty() {
            return Ok(());
        }

        let saved = Self::load(path)?;

        saved.lock().sessions.clear();

        for (cluster, owner) in &saved.lock().owners {
            self.record_cluster(cluster, owner.as_ref());
        }

        for (cluster, nodes) in &saved.lock().clusters {
            for (key, node) in nodes {
                self.record(cluster, key, node);
            }
        }

        *self.lock() = std::mem::take(&mut *saved.lock());

        Ok(())
    }

    pub fn restore(&self, cluster: String, key: String, revoked: bool, drained: bool, seen: u64) {
        self.lock().clusters.entry(cluster).or_default().insert(
            key,
            Node {
                revoked,
                drained,
                seen,
            },
        );
    }

    pub fn restore_cluster(&self, cluster: String, owner: Option<Owner>) {
        self.lock().owners.insert(cluster, owner);
    }

    pub fn restore_session(&self, cluster: String, id: String, expires: u64) {
        self.lock().sessions.insert(id, Session { cluster, expires });
    }

    fn record_cluster(&self, cluster: &str, owner: Option<&Owner>) {
        self.journal.record(|| Change::Cluster {
            cluster: cluster.to_string(),
            email: owner.map(|owner| owner.email.clone()),
            password: owner.map(|owner| owner.password.clone()),
            join_token: owner.map(|owner| owner.join_token.clone()),
        });
    }

    /// Accepts a cluster that existed before the owners.
    pub async fn keep(&self, cluster: &str) -> std::io::Result<()> {
        if self.exists(cluster) {
            return Ok(());
        }

        self.lock().owners.insert(cluster.to_string(), None);
        self.record_cluster(cluster, None);

        self.save().await
    }

    fn exists(&self, cluster: &str) -> bool {
        self.lock().owners.contains_key(cluster)
    }

    pub fn owner(&self, cluster: &str) -> Option<Owner> {
        self.lock().owners.get(cluster).cloned().flatten()
    }

    pub fn find(&self, email: &str) -> Option<(String, Owner)> {
        let nodes = self.lock();
        let (cluster, owner) = nodes.owners.iter().find(|(_, owner)| owner.as_ref().is_some_and(|owner| owner.email == email))?;

        Some((cluster.clone(), owner.clone()?))
    }

    /// Creates a cluster, or gives an owner to one that has none.
    pub async fn create(&self, cluster: &str, owner: Owner, address: Option<IpAddr>) -> Result<(), Denied> {
        self.add_owner(cluster, owner, address)?;

        self.save().await.map_err(|_| NOT_SAVED)
    }

    fn add_owner(&self, cluster: &str, owner: Owner, address: Option<IpAddr>) -> Result<(), Denied> {
        let mut nodes = self.lock();
        let known = nodes.owners.get(cluster);

        if known.is_some_and(Option::is_some) {
            return Err(OWNED);
        }

        if nodes.owners.values().flatten().any(|other| other.email == owner.email) {
            return Err((StatusCode::CONFLICT, "this email already has a cluster on this server"));
        }

        if known.is_none() {
            let mut creations = self.creations.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

            if address.is_some_and(|address| creations.full(address, identity::now(), ADDRESS_CLUSTERS)) {
                return Err((StatusCode::TOO_MANY_REQUESTS, "too many new clusters from this address today"));
            }

            if nodes.owners.len() >= TOTAL_CLUSTERS {
                return Err((StatusCode::TOO_MANY_REQUESTS, "too many clusters"));
            }

            if let Some(address) = address {
                *creations.counts.entry(address).or_default() += 1;
            }
        }

        self.record_cluster(cluster, Some(&owner));
        nodes.owners.insert(cluster.to_string(), Some(owner));

        Ok(())
    }

    /// Signs in with the password that was just checked. It fails when that password changed in the meantime.
    pub async fn open_session(&self, cluster: &str, password: &str) -> Result<String, Denied> {
        let token = self.add_session(cluster, password)?;

        self.save().await.map_err(|_| NOT_SAVED)?;

        Ok(token)
    }

    fn add_session(&self, cluster: &str, password: &str) -> Result<String, Denied> {
        let mut nodes = self.lock();
        let current = nodes.owners.get(cluster).and_then(Option::as_ref);

        if current.is_none_or(|owner| owner.password != password) {
            return Err(BAD_LOGIN);
        }

        let now = identity::now();

        nodes.sessions.retain(|_, session| session.expires > now);
        self.journal.record(|| Change::ForgetSessions { before: now });

        let held = nodes.sessions.iter().filter(|(_, session)| session.cluster == cluster);
        let oldest = held.clone().min_by_key(|(_, session)| session.expires).map(|(id, _)| id.clone());

        if let Some(id) = oldest.filter(|_| held.count() >= CLUSTER_SESSIONS) {
            nodes.sessions.remove(&id);
            self.journal.record(|| Change::DropSession { id });
        }

        let token = cluster::create_session();
        let id = digest(&token);
        let expires = now + SESSION_SECS;

        self.journal.record(|| Change::Session {
            cluster: cluster.to_string(),
            id: id.clone(),
            expires,
        });

        nodes.sessions.insert(
            id,
            Session {
                cluster: cluster.to_string(),
                expires,
            },
        );

        Ok(token)
    }

    /// The cluster and the join token a session opens.
    fn session(&self, token: &str) -> Option<(String, String)> {
        let nodes = self.lock();
        let session = nodes.sessions.get(&digest(token)).filter(|session| session.expires > identity::now())?;
        let owner = nodes.owners.get(&session.cluster)?.as_ref()?;

        Some((session.cluster.clone(), owner.join_token.clone()))
    }

    pub async fn end_session(&self, token: &str) -> Result<(), Denied> {
        let id = digest(token);

        self.lock().sessions.remove(&id);
        self.journal.record(|| Change::DropSession { id });

        self.save().await.map_err(|_| NOT_SAVED)
    }

    /// Changes the password and ends every session and recovery of the cluster.
    pub async fn set_password(&self, cluster: &str, password: String) -> Result<(), Denied> {
        self.replace_password(cluster, password)?;

        self.save().await.map_err(|_| NOT_SAVED)
    }

    fn replace_password(&self, cluster: &str, password: String) -> Result<(), Denied> {
        let mut nodes = self.lock();
        let owner = nodes.owners.get_mut(cluster).and_then(Option::as_mut).ok_or(BAD_LOGIN)?;

        owner.password = password;
        self.record_cluster(cluster, Some(owner));

        nodes.sessions.retain(|_, session| session.cluster != cluster);
        self.journal.record(|| Change::DropSessions {
            cluster: cluster.to_string(),
        });
        self.recoveries().retain(|_, recovery| recovery.cluster != cluster);

        Ok(())
    }

    fn recoveries(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.recoveries.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Starts a recovery, which replaces the previous one of the cluster.
    pub fn open_recovery(&self, cluster: &str, now: u64) -> String {
        let token = cluster::random();
        let mut recoveries = self.recoveries();

        recoveries.retain(|_, recovery| recovery.cluster != cluster && recovery.expires > now);
        recoveries.insert(
            digest(&token),
            Session {
                cluster: cluster.to_string(),
                expires: now + RECOVERY_SECS,
            },
        );

        token
    }

    /// Takes a recovery token, which works once, and returns its cluster.
    pub fn take_recovery(&self, token: &str, now: u64) -> Option<String> {
        let recovery = self.recoveries().remove(&digest(token))?;

        (recovery.expires > now).then_some(recovery.cluster)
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

    /// Writes the file away from the threads that serve requests. The write goes on when the caller gives up.
    async fn save(&self) -> std::io::Result<()> {
        let Some(file) = self.file.clone() else {
            return Ok(());
        };

        let nodes = self.nodes.clone();

        tokio::task::spawn_blocking(move || file.write(&nodes)).await?
    }

    fn revoked(&self, cluster: &str, key: &str) -> Option<bool> {
        self.lock().clusters.get(cluster)?.get(key).map(|node| node.revoked)
    }

    async fn admit(&self, cluster: &str, key: &str, joining: bool, address: Option<IpAddr>) -> Result<(), Denied> {
        if !self.add_key(cluster, key, joining, address)? {
            return Ok(());
        }

        self.save().await.map_err(|_| KEY_NOT_SAVED)
    }

    /// Answers whether the registry changed.
    fn add_key(&self, cluster: &str, key: &str, joining: bool, address: Option<IpAddr>) -> Result<bool, Denied> {
        let mut nodes = self.lock();
        let now = identity::now();

        let node = if let Some(node) = nodes.clusters.get_mut(cluster).and_then(|keys| keys.get_mut(key)) {
            if node.revoked {
                return Err(BAD_NODE);
            }

            if now.saturating_sub(node.seen) < REFRESH_KEY_SECS {
                return Ok(false);
            }

            node.seen = now;

            node.clone()
        } else {
            if !joining {
                return Err(BAD_NODE);
            }

            let mut joins = self.joins.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

            if address.is_some_and(|address| joins.full(address, now, ADDRESS_KEYS)) {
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

        Ok(true)
    }

    pub fn drained(&self, cluster: &str, key: &str) -> bool {
        self.lock().clusters.get(cluster).and_then(|keys| keys.get(key)).is_some_and(|node| node.drained)
    }

    pub async fn revoke(&self, cluster: &str, prefix: &str) -> Result<String, Denied> {
        let key = self.change(cluster, prefix, |node| {
            node.revoked = true;
            node.seen = identity::now();
        })?;

        self.save().await.map_err(|_| KEY_NOT_SAVED)?;

        Ok(key)
    }

    pub async fn drain(&self, cluster: &str, prefix: &str, drained: bool) -> Result<String, Denied> {
        let key = self.change(cluster, prefix, |node| node.drained = drained)?;

        self.save().await.map_err(|_| KEY_NOT_SAVED)?;

        Ok(key)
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

        Ok(key.clone())
    }
}

/// Replaces a file with one that only the user can read.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);

    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

    options.open(path)?.write_all(bytes)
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
        || (method == Method::GET && matches!(segments(path).as_slice(), ["v1", "modules", _] | ["v1", "tasks", _, "inputs", _]))
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    text(headers, header::AUTHORIZATION.as_str())?.strip_prefix("Bearer ")
}

fn operator(app: &App, parts: &Parts) -> Result<Caller, Denied> {
    let token =
        bearer(&parts.headers).filter(|token| cluster::valid_admin(token) || cluster::valid_session(token)).ok_or(BAD_TOKEN)?;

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
        None if !join_token.is_empty() && app.registry.exists(&cluster) => {}
        None if !join_token.is_empty() => return Err(NO_CLUSTER),
        _ => return Err(BAD_NODE),
    }

    Ok(Caller {
        cluster,
        key: Some(key.to_string()),
        join_token: join_token.to_string(),
        address: None,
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
        (_, "/v1/agents/register" | "/v1/cluster" | "/v1/password") => REGISTER_BYTES,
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
    let caller = if parts.headers.contains_key(KEY_HEADER) { agent(app, &parts) } else { operator(app, &parts) };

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
        let (shared, cluster, signer, signed) = (app.clone(), caller.cluster.clone(), key.clone(), body.clone());

        let (checked, returned) =
            digesting(&body, move || (check_signature(&shared, &parts, &cluster, &signer, &signed), parts)).await?;

        checked?;
        parts = returned;
        app.registry.admit(&caller.cluster, key, !caller.join_token.is_empty(), address).await?;
    }

    app.rates.cluster(&caller.cluster, node)?;
    parts.extensions.insert(Caller { address, ..caller });

    Ok(next.run(Request::from_parts(parts, Body::from(body))).await)
}

pub async fn auth(State(app): State<App>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();

    admit(&app, parts, body, next).await.unwrap_or_else(IntoResponse::into_response)
}

/// The public address of a caller that brings no token.
#[derive(Clone)]
pub struct Visitor(pub Option<IpAddr>);

async fn admit_visitor(app: &App, mut parts: Parts, body: Body, next: Next) -> Result<Response, Denied> {
    let address = address::of(&parts, &app.limits.dashboards);

    app.rates.address(address, false)?;

    let body = tokio::time::timeout(READ_START, receive(body, REGISTER_BYTES))
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "the request took too long"))?
        .ok_or((StatusCode::PAYLOAD_TOO_LARGE, "the request body is too large"))?;

    parts.extensions.insert(Visitor(address));

    Ok(next.run(Request::from_parts(parts, Body::from(body))).await)
}

/// Lets anyone in, with the limits of an address.
pub async fn open(State(app): State<App>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();

    admit_visitor(&app, parts, body, next).await.unwrap_or_else(IntoResponse::into_response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(email: &str) -> Owner {
        Owner {
            email: email.into(),
            password: "hash".into(),
            join_token: "join".into(),
        }
    }

    #[tokio::test]
    async fn registry_keeps_revocations_per_cluster_across_restarts() {
        let path = std::env::temp_dir().join(format!("synapse-nodes-{}.json", std::process::id()));
        let key = "ab".repeat(32);

        let registry = Registry::load(Some(path.clone())).unwrap();
        registry.admit("one", &key, true, None).await.unwrap();
        registry.admit("two", &key, true, None).await.unwrap();
        registry.revoke("one", "abab").await.unwrap();

        let registry = Registry::load(Some(path.clone())).unwrap();

        assert!(registry.admit("one", &key, true, None).await.is_err());
        assert!(registry.admit("two", &key, false, None).await.is_ok());
        assert!(registry.admit("three", &key, false, None).await.is_err());

        fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_drained_node_stays_drained_across_restarts() {
        let path = std::env::temp_dir().join(format!("synapse-drained-{}.json", std::process::id()));
        let registry = Registry::load(Some(path.clone())).unwrap();

        registry.admit("one", "abc", true, None).await.unwrap();
        registry.drain("one", "ab", true).await.unwrap();

        let registry = Registry::load(Some(path.clone())).unwrap();

        assert!(registry.drained("one", "abc"));
        assert!(registry.admit("one", "abc", false, None).await.is_ok());

        registry.drain("one", "ab", false).await.unwrap();

        assert!(!registry.drained("one", "abc"));
        assert!(registry.drain("two", "ab", true).await.is_err());

        fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn registry_ignores_the_format_without_clusters() {
        let path = std::env::temp_dir().join(format!("synapse-old-nodes-{}.json", std::process::id()));
        fs::write(&path, r#"{"abc":{"revoked":false}}"#).unwrap();

        let registry = Registry::load(Some(path.clone())).unwrap();

        assert!(registry.admit("one", "abc", false, None).await.is_err());

        fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn one_address_cannot_fill_the_registry() {
        let registry = Registry::load(None).unwrap();
        let registry = &registry;
        let join = |number: usize, last| async move {
            registry.admit(&format!("cluster-{number}"), "key", true, Some(IpAddr::from([1, 1, 1, last]))).await
        };

        for number in 0..ADDRESS_KEYS {
            join(number, 1).await.unwrap();
        }

        assert!(join(ADDRESS_KEYS, 1).await.is_err());
        assert!(join(0, 1).await.is_ok());
        assert!(join(ADDRESS_KEYS, 2).await.is_ok());
    }

    #[tokio::test]
    async fn a_registry_without_owners_keeps_its_clusters() {
        let path = std::env::temp_dir().join(format!("synapse-owners-{}.json", std::process::id()));
        fs::write(&path, r#"{"clusters":{"one":{"abc":{"revoked":false,"seen":1}}}}"#).unwrap();

        let registry = Registry::load(Some(path.clone())).unwrap();

        assert!(registry.exists("one") && !registry.exists("two"));
        assert!(registry.owner("one").is_none());

        registry.create("one", owner("ana@example.com"), None).await.unwrap();

        let session = registry.open_session("one", "hash").await.unwrap();
        let registry = Registry::load(Some(path.clone())).unwrap();

        assert_eq!(registry.owner("one").unwrap().email, "ana@example.com");
        assert_eq!(registry.session(&session).unwrap().0, "one");
        assert!(registry.create("two", owner("ana@example.com"), None).await.is_err());
        assert!(registry.create("one", owner("bia@example.com"), None).await.is_err());

        let saved = fs::read_to_string(&path).unwrap();

        assert!(!saved.contains(&session));

        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);

        fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_new_password_ends_sessions_and_recoveries() {
        let registry = Registry::load(None).unwrap();

        registry.create("one", owner("ana@example.com"), None).await.unwrap();

        let session = registry.open_session("one", "hash").await.unwrap();
        let recovery = registry.open_recovery("one", identity::now());

        registry.set_password("one", "other".into()).await.unwrap();

        assert!(registry.session(&session).is_none());
        assert_eq!(registry.take_recovery(&recovery, identity::now()), None);
        assert!(registry.open_session("one", "hash").await.is_err());
    }

    #[tokio::test]
    async fn a_session_expires() {
        let registry = Registry::load(None).unwrap();

        registry.create("one", owner("ana@example.com"), None).await.unwrap();

        let session = registry.open_session("one", "hash").await.unwrap();

        registry.lock().sessions.values_mut().for_each(|session| session.expires = identity::now());

        assert!(registry.session(&session).is_none());
    }

    #[test]
    fn a_recovery_works_once_and_for_half_an_hour() {
        let registry = Registry::load(None).unwrap();
        let used = registry.open_recovery("one", 1000);

        assert_eq!(registry.take_recovery(&used, 1000 + RECOVERY_SECS - 1).as_deref(), Some("one"));
        assert_eq!(registry.take_recovery(&used, 1000), None);

        let late = registry.open_recovery("one", 1000);

        assert_eq!(registry.take_recovery(&late, 1000 + RECOVERY_SECS), None);

        let replaced = registry.open_recovery("one", 1000);
        let last = registry.open_recovery("one", 1000);

        assert_eq!(registry.take_recovery(&replaced, 1000), None);
        assert!(!registry.recoveries().contains_key(&last));
        assert!(registry.take_recovery(&last, 1000).is_some());
    }

    #[tokio::test]
    async fn one_address_cannot_take_every_cluster() {
        let registry = Registry::load(None).unwrap();
        let registry = &registry;
        let create = |number: usize, last| async move {
            let owner = owner(&format!("{number}@example.com"));

            registry.create(&format!("cluster-{number}"), owner, Some(IpAddr::from([1, 1, 1, last]))).await
        };

        for number in 0..ADDRESS_CLUSTERS {
            create(number, 1).await.unwrap();
        }

        assert!(create(ADDRESS_CLUSTERS, 1).await.is_err());
        assert!(create(ADDRESS_CLUSTERS, 2).await.is_ok());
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
