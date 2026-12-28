use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use synapse_core::accounts::{NO_OWNER, SESSION_SECS, SHARE_SECS};
use synapse_core::limits::Denied;
use synapse_protocol::{cluster, identity, ClusterInfo, Credentials, SessionInfo};

use crate::auth::{bearer, Caller, Visitor};
use crate::{App, Common};

const BAD_REQUEST: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "the request is not valid");
const NO_MAIL: Denied = (StatusCode::NOT_IMPLEMENTED, "this server sends no email: run `synapse reset-password` on its machine");

fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T, Denied> {
    serde_json::from_slice(body).map_err(|_| BAD_REQUEST)
}

pub async fn create(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ClusterInfo>, Denied> {
    let admin = bearer(&headers).is_some_and(cluster::valid_admin);
    let place = (caller.cluster.as_str(), caller.join_token.as_str());
    let owner: Credentials = read(&body)?;
    let email = cluster::email(&owner.email).unwrap_or_default();
    let (known, owned) = (app.registry.exists(place.0), app.registry.owner(place.0).is_some());

    app.accounts.create(&app.registry, place, owner, admin, caller.address, app.elsewhere(place.0, &email)).await?;

    if let Err(denied) = app.journal.saved().await {
        if !owned {
            app.registry.disown(place.0, known);
        }

        return Err(denied);
    }

    Ok(crate::nodes::cluster(State(app), Extension(caller)).await)
}

pub async fn sign_in(
    State(app): State<App>,
    Extension(Visitor(address)): Extension<Visitor>,
    body: Bytes,
) -> Result<Json<SessionInfo>, Denied> {
    let token = app.accounts.sign_in(&app.registry, read(&body)?, address).await?;

    app.journal.saved().await?;

    Ok(Json(SessionInfo {
        token,
        expires_secs: SESSION_SECS,
    }))
}

pub async fn sign_out(State(app): State<App>, headers: HeaderMap) -> Result<StatusCode, Denied> {
    app.registry.end_session(bearer(&headers).unwrap_or_default()).await?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
struct Offer {
    /// The SHA-256, in lowercase hexadecimal, of a secret that only the application holds.
    secret_sha256: String,
}

#[derive(Serialize)]
pub struct ShareInfo {
    code: String,
    expires_secs: u64,
}

/// Gives an application a session of its own, without showing it the one of the owner.
pub async fn share(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ShareInfo>, Denied> {
    if bearer(&headers).is_some_and(cluster::valid_application_session) {
        return Err((StatusCode::FORBIDDEN, "an application cannot share its session"));
    }

    let request: Offer = read(&body)?;

    if !cluster::lower_hex(&request.secret_sha256) {
        return Err(BAD_REQUEST);
    }

    app.registry.owner(&caller.cluster).ok_or(NO_OWNER)?;

    Ok(Json(ShareInfo {
        code: app.registry.share_session(&caller.cluster, request.secret_sha256, identity::now()),
        expires_secs: SHARE_SECS,
    }))
}

#[derive(Deserialize)]
struct Claim {
    code: String,
    secret: String,
}

pub async fn claim(State(app): State<App>, body: Bytes) -> Result<Json<SessionInfo>, Denied> {
    let request: Claim = read(&body)?;
    let token = app.registry.claim_session(&request.code, &request.secret, identity::now()).await?;

    app.journal.saved().await?;

    Ok(Json(SessionInfo {
        token,
        expires_secs: SESSION_SECS,
    }))
}

#[derive(Deserialize)]
struct NewPassword {
    current: String,
    password: String,
}

pub async fn change(State(app): State<App>, Extension(caller): Extension<Caller>, body: Bytes) -> Result<StatusCode, Denied> {
    let request: NewPassword = read(&body)?;

    app.accounts.change(&app.registry, &caller.cluster, request.current, request.password).await?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
struct Forgotten {
    email: String,
}

/// Answers the same whether the email has a cluster or not, before looking for it.
pub async fn forgot(
    State(app): State<App>,
    Extension(Visitor(address)): Extension<Visitor>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    let mail = app.mail.clone().ok_or(NO_MAIL)?;
    let request: Forgotten = read(&body)?;

    let Some(place) = mail.place() else {
        tracing::warn!("a recovery email was not sent: too many wait to be sent");

        return Ok(StatusCode::ACCEPTED);
    };

    let Some(email) = app.accounts.forgot(&request.email, address)? else {
        return Ok(StatusCode::ACCEPTED);
    };

    tokio::spawn(async move {
        let sender = mail.clone();

        let work = move || {
            let Some((cluster, _)) = app.registry.find(&email) else {
                return;
            };

            let token = app.registry.open_recovery(&cluster, identity::now());

            if let Err(error) = mail.recover(&email, &token) {
                tracing::warn!("a recovery email was not sent: {error}");
            }
        };

        sender.deliver(place, work).await;
    });

    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct Reset {
    token: String,
    password: String,
}

pub async fn reset(
    State(app): State<App>,
    Extension(Visitor(address)): Extension<Visitor>,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    let request: Reset = read(&body)?;

    app.accounts.reset(&app.registry, &request.token, request.password, address).await?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

/// Tells that a caller of `reset_here` showed the key file of the server that it reached.
#[derive(Clone)]
pub struct Local;

pub fn check_local(app: &Common, headers: &HeaderMap) -> Result<Local, Denied> {
    app.accounts.check_local_key(headers.get(cluster::LOCAL_HEADER).map(|key| key.as_bytes())).map(|()| Local)
}

/// Resets a password for whoever can read the key file of the server.
pub async fn reset_here(
    State(app): State<App>,
    shown: Option<Extension<Local>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Denied> {
    if shown.is_none() {
        check_local(&app, &headers)?;
    }

    let owner: Credentials = read(&body)?;

    app.accounts.reset_here(&app.registry, owner).await?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}
