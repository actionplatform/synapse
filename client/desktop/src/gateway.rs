use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::Result;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use synapse_protocol::{Credentials, CONNECT_SECS, TRANSFER_SECS};

use crate::docker;
use crate::session::{self, Reach, Session};

pub const KEY_HEADER: &str = "x-synapse-desktop";

const POLICY: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data:; font-src 'self' data:; connect-src 'self' https://raw.githubusercontent.com; \
    object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

const HASHED_ASSETS: &str = "/_next/static/";
const ANSWER_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 60 });

pub struct Asset {
    pub bytes: Vec<u8>,
    pub mime: String,
}

type Assets = Box<dyn Fn(&str) -> Option<Asset> + Send + Sync>;

/// Serves the dashboard to the window, forwards its `/v1` calls and controls the session.
pub struct Gateway {
    session: Arc<Mutex<Session>>,
    reach: Reach,
    key: String,
    assets: Assets,
    client: reqwest::Client,
    uploads: reqwest::Client,
}

type App = Arc<Gateway>;

#[derive(Deserialize)]
struct StartServer {
    shared: bool,
    owner: Option<Credentials>,
}

#[derive(Deserialize)]
struct Act {
    action: docker::Action,
}

#[derive(Deserialize)]
struct RemoteInstall {
    allowed: bool,
}

#[derive(Deserialize)]
struct SignIn {
    address: String,
    owner: Credentials,
}

#[derive(Deserialize)]
struct Join {
    address: String,
    token: String,
}

fn detail(status: StatusCode, text: impl ToString) -> Response {
    (status, Json(json!({ "detail": text.to_string() }))).into_response()
}

pub fn lock(session: &Mutex<Session>) -> MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Gateway {
    pub fn new(session: Arc<Mutex<Session>>, key: String, assets: Assets) -> Result<Self> {
        let limited = || {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(CONNECT_SECS))
        };
        let reach = lock(&session).reach();

        Ok(Self {
            session,
            reach,
            key,
            assets,
            client: limited().read_timeout(ANSWER_LIMIT).build()?,
            uploads: limited().timeout(Duration::from_secs(TRANSFER_SECS)).build()?,
        })
    }

    pub fn router(self) -> Router {
        let app: App = Arc::new(self);

        let control = Router::new()
            .route("/desktop/state", get(state))
            .route("/desktop/server", post(start_server))
            .route("/desktop/join", post(join))
            .route("/desktop/sign-in", post(sign_in))
            .route("/desktop/sign-out", post(sign_out))
            .route("/desktop/leave", post(leave))
            .route("/desktop/remote-install", post(remote_install))
            .route("/desktop/docker", get(engine).post(act_on_engine))
            .layer(middleware::from_fn_with_state(app.clone(), only_the_window));

        Router::new()
            .route("/", get(|| async { Redirect::temporary("/dashboard/nodes") }))
            .route("/config", get(config))
            .route("/v1/{*path}", any(forward))
            .merge(control)
            .fallback(get(asset))
            .layer(middleware::from_fn(protect))
            .with_state(app)
    }
}

async fn only_the_window(State(app): State<App>, headers: HeaderMap, request: Request, next: Next) -> Response {
    let known = headers.get(KEY_HEADER).is_some_and(|value| value.as_bytes() == app.key.as_bytes());

    if !known {
        return detail(StatusCode::FORBIDDEN, "only the desktop window may do this");
    }

    next.run(request).await
}

async fn protect(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();

    headers.insert("content-security-policy", HeaderValue::from_static(POLICY));
    headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.entry(CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));

    response
}

async fn change(app: App, act: impl FnOnce(&mut Session) -> Result<()> + Send + 'static) -> Response {
    let changed = tokio::task::spawn_blocking(move || {
        let mut session = lock(&app.session);

        act(&mut session).map(|()| session.state())
    })
    .await;

    match changed {
        Ok(Ok(state)) => Json::<session::State>(state).into_response(),
        Ok(Err(error)) => detail(StatusCode::BAD_REQUEST, format!("{error:#}")),
        Err(error) => detail(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn state(State(app): State<App>) -> Response {
    change(app, |_| Ok(())).await
}

async fn start_server(State(app): State<App>, Json(request): Json<StartServer>) -> Response {
    change(app, move |session| session.start_server(request.shared, request.owner)).await
}

async fn join(State(app): State<App>, Json(request): Json<Join>) -> Response {
    change(app, move |session| session.join(&request.address, &request.token)).await
}

async fn sign_in(State(app): State<App>, Json(request): Json<SignIn>) -> Response {
    change(app, move |session| session.sign_in(&request.address, &request.owner)).await
}

async fn sign_out(State(app): State<App>) -> Response {
    change(app, Session::sign_out).await
}

async fn leave(State(app): State<App>) -> Response {
    change(app, Session::leave).await
}

async fn remote_install(State(app): State<App>, Json(request): Json<RemoteInstall>) -> Response {
    change(app, move |session| session.allow_remote_install(request.allowed)).await
}

async fn engine() -> Response {
    match tokio::task::spawn_blocking(docker::look).await {
        Ok(engine) => Json(engine).into_response(),
        Err(error) => detail(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn act_on_engine(Json(request): Json<Act>) -> Response {
    let done = tokio::task::spawn_blocking(move || docker::act(request.action).map(|()| docker::look())).await;

    match done {
        Ok(Ok(engine)) => Json(engine).into_response(),
        Ok(Err(error)) => detail(StatusCode::BAD_REQUEST, format!("{error:#}")),
        Err(error) => detail(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn config(State(app): State<App>) -> Response {
    let servers = app.reach.addresses();

    Json(json!({ "server": servers.first(), "servers": servers })).into_response()
}

async fn forward(State(app): State<App>, request: Request) -> Response {
    let upstream = app.reach.upstream();

    let Some(upstream) = upstream else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "not connected to a server");
    };

    let (parts, body) = request.into_parts();
    let target = parts.uri.path_and_query().map_or("/", |target| target.as_str());
    let has_body = parts.headers.contains_key(CONTENT_LENGTH);
    let client = if has_body { &app.uploads } else { &app.client };
    let mut call = client.request(parts.method, format!("{upstream}{target}"));

    for name in [AUTHORIZATION, CONTENT_TYPE, CONTENT_LENGTH] {
        if let Some(value) = parts.headers.get(&name) {
            call = call.header(name, value);
        }
    }

    if has_body {
        call = call.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }

    match call.send().await {
        Ok(answer) => {
            let status = answer.status();
            let kind =
                answer.headers().get(CONTENT_TYPE).cloned().unwrap_or(HeaderValue::from_static("application/octet-stream"));

            (status, [(CONTENT_TYPE, kind)], Body::from_stream(answer.bytes_stream())).into_response()
        }
        Err(_) => detail(StatusCode::BAD_GATEWAY, "synapse server unreachable"),
    }
}

async fn asset(State(app): State<App>, uri: Uri) -> Response {
    match (app.assets)(uri.path()) {
        Some(asset) => {
            let mut response = ([(CONTENT_TYPE, asset.mime)], asset.bytes).into_response();

            if uri.path().starts_with(HASHED_ASSETS) {
                let forever = HeaderValue::from_static("public, max-age=31536000, immutable");

                response.headers_mut().insert(CACHE_CONTROL, forever);
            }

            response
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
