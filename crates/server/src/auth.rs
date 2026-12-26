use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use synapse_protocol::identity::{self, JOIN_HEADER, KEY_HEADER, SIGNATURE_HEADER, TIME_HEADER};

use crate::{App, MAX_BODY};

#[derive(Clone)]
pub struct Caller(pub Option<String>);

#[derive(Serialize, Deserialize, Clone)]
struct Node {
    revoked: bool,
}

pub struct Registry {
    path: Option<PathBuf>,
    nodes: Mutex<BTreeMap<String, Node>>,
}

impl Registry {
    pub fn load(path: Option<PathBuf>) -> std::io::Result<Self> {
        let nodes = match &path {
            Some(path) if path.is_file() => serde_json::from_slice(&fs::read(path)?)?,
            _ => BTreeMap::new(),
        };

        Ok(Self {
            path,
            nodes: Mutex::new(nodes),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Node>> {
        self.nodes.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, nodes: &BTreeMap<String, Node>) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        fs::write(path, serde_json::to_vec_pretty(nodes)?)
    }

    fn admit(&self, key: &str, may_join: bool) -> bool {
        let mut nodes = self.lock();

        if let Some(node) = nodes.get(key) {
            return !node.revoked;
        }

        if !may_join {
            return false;
        }

        nodes.insert(key.to_string(), Node { revoked: false });

        self.save(&nodes).is_ok()
    }

    pub fn revoke(&self, prefix: &str) -> Result<String, StatusCode> {
        let mut nodes = self.lock();
        let matches: Vec<String> = nodes.keys().filter(|key| key.starts_with(prefix)).cloned().collect();

        let [key] = matches.as_slice() else {
            return Err(StatusCode::NOT_FOUND);
        };

        nodes.insert(key.clone(), Node { revoked: true });
        self.save(&nodes).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        Ok(key.clone())
    }
}

fn agent_route(method: &Method, path: &str) -> bool {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();

    match parts.as_slice() {
        ["v1", "agents", "register"] => method == Method::POST,
        ["v1", "tasks", "next"] | ["v1", "modules", _] => method == Method::GET,
        ["v1", "tasks", _, "inputs", _] => method == Method::GET,
        ["v1", "tasks", _, "outputs", _] => method == Method::PUT,
        ["v1", "tasks", _, "heartbeat" | "complete"] => method == Method::POST,
        _ => false,
    }
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

pub async fn auth(State(app): State<App>, request: Request, next: Next) -> Response {
    if request.headers().contains_key(KEY_HEADER) {
        return agent_auth(app, request, next).await;
    }

    let admin = text(request.headers(), header::AUTHORIZATION.as_str())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|token| token == app.token);

    let operator_route = request.uri().path() != "/v1/tasks/next" && !request.uri().path().starts_with("/v1/agents/");

    if !admin || !operator_route {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let mut request = request;
    request.extensions_mut().insert(Caller(None));

    next.run(request).await
}

async fn agent_auth(app: App, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();

    if !agent_route(&parts.method, parts.uri.path()) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let Ok(body) = to_bytes(body, MAX_BODY).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };

    let key = text(&parts.headers, KEY_HEADER).unwrap_or_default().to_string();
    let signature = text(&parts.headers, SIGNATURE_HEADER).unwrap_or_default();
    let time = text(&parts.headers, TIME_HEADER).and_then(|value| value.parse().ok()).unwrap_or(0);
    let target = parts.uri.path_and_query().map_or("/", |target| target.as_str());

    if !identity::verify(&key, signature, parts.method.as_str(), target, time, &body) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let may_join = parts.uri.path() == "/v1/agents/register"
        && text(&parts.headers, JOIN_HEADER).is_some_and(|token| token == app.join_token);

    if !app.registry.admit(&key, may_join) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    parts.extensions.insert(Caller(Some(key)));

    next.run(Request::from_parts(parts, Body::from(body))).await
}
