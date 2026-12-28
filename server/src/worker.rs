use axum::extract::Path;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};

const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src data:; \
    worker-src 'self'; connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'";
const TASK_POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'";

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("worker/", $name)))),*]
    };
}

const FILES: &[(&str, &str)] = files![
    "agent.js",
    "client.js",
    "errno.js",
    "files.js",
    "limits.js",
    "page.js",
    "style.css",
    "task-worker.js",
    "task.js",
    "vendor/noble-ed25519/LICENSE",
    "vendor/noble-ed25519/index.js",
    "vendor/noble-hashes/LICENSE",
    "vendor/noble-hashes/_md.js",
    "vendor/noble-hashes/_u64.js",
    "vendor/noble-hashes/sha2.js",
    "vendor/noble-hashes/utils.js",
    "wasi.js",
];

fn holds(request: &HeaderMap, etag: &str) -> bool {
    let known = request.get_all(header::IF_NONE_MATCH).iter().filter_map(|value| value.to_str().ok());

    known.flat_map(|value| value.split(',')).any(|tag| {
        let tag = tag.trim();

        tag == "*" || tag.trim_start_matches("W/") == etag.trim_start_matches("W/")
    })
}

fn answer(request: &HeaderMap, kind: &'static str, policy: &'static str, body: &'static str) -> Response {
    let etag = format!("W/\"{}\"", hex::encode(Sha256::digest(body)));
    let cached = holds(request, &etag);
    let headers = [(header::ETAG, etag), (header::CACHE_CONTROL, "no-cache".to_string())];

    let content = [
        (header::CONTENT_TYPE, kind),
        (header::CONTENT_SECURITY_POLICY, policy),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];

    if cached {
        return (StatusCode::NOT_MODIFIED, headers, content).into_response();
    }

    (headers, content, body).into_response()
}

pub async fn page(request: HeaderMap) -> Response {
    answer(&request, "text/html; charset=utf-8", PAGE_POLICY, include_str!("worker/index.html"))
}

pub async fn file(Path(path): Path<String>, request: HeaderMap) -> Response {
    let Some((name, body)) = FILES.iter().find(|(name, _)| *name == path) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let kind = match name.rsplit('.').next() {
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => "text/plain; charset=utf-8",
    };

    let policy = if *name == "task-worker.js" { TASK_POLICY } else { PAGE_POLICY };

    answer(&request, kind, policy, body)
}
