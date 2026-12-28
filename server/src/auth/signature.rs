use axum::http::header;
use axum::http::request::Parts;
use axum::http::StatusCode;
use synapse_core::accounts::BAD_NODE;
use synapse_core::limits::Denied;
use synapse_protocol::identity::{self, NONCE_HEADER, SIGNATURE_HEADER, TIME_HEADER};

use super::text;
use crate::App;

pub(super) const OLD_NODE: Denied = (StatusCode::UNAUTHORIZED, "this agent is too old for the server: update it");

pub(super) fn old_signature_allowed(now: u64) -> Result<(), Denied> {
    (now < identity::OLD_SIGNATURE_UNTIL).then_some(()).ok_or(OLD_NODE)
}

/// The names the caller may have signed: the configured ones or, without them, the one it asked for.
fn hosts(app: &App, parts: &Parts) -> Vec<String> {
    if app.hosts.is_empty() {
        let host = text(&parts.headers, header::HOST.as_str()).or(parts.uri.authority().map(|name| name.as_str()));

        return host.map(str::to_ascii_lowercase).into_iter().collect();
    }

    app.hosts.clone()
}

pub(super) fn check_signature(app: &App, parts: &Parts, cluster: &str, key: &str, digest: &str) -> Result<(), Denied> {
    let signature = text(&parts.headers, SIGNATURE_HEADER).unwrap_or_default();
    let time = text(&parts.headers, TIME_HEADER).and_then(|value| value.parse().ok()).unwrap_or(0);
    let target = parts.uri.path_and_query().map_or("/", |target| target.as_str());

    let Some(nonce) = text(&parts.headers, NONCE_HEADER) else {
        old_signature_allowed(identity::now())?;

        let message = identity::old_message(parts.method.as_str(), target, time, digest);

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
                digest,
            });

            identity::verify(key, signature, time, &message)
        });

    if !valid {
        return Err(BAD_NODE);
    }

    app.nonces.accept(cluster, key, nonce, time)
}
