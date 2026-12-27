use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use synapse_protocol::cluster::{self, valid_password};
use synapse_protocol::{identity, ClusterInfo, Credentials, SessionInfo};
use tokio::sync::Semaphore;

use crate::auth::{self, bearer, Caller, Owner, Visitor, BAD_LOGIN, OWNED, SESSION_SECS, SHARE_SECS};
use crate::limits::Denied;
use crate::mail::Mail;
use crate::{App, Shared};

const WINDOW: Duration = Duration::from_secs(15 * 60);
const ADDRESS_LOGINS: usize = 50;
const EMAIL_LOGINS: usize = 20;
const ADDRESS_RECOVERIES: usize = 10;
const EMAIL_RECOVERIES: usize = 3;
const HASHES: usize = 2;
const HASH_WAIT: Duration = Duration::from_secs(10);

const TOO_MANY: Denied = (StatusCode::TOO_MANY_REQUESTS, "too many attempts, wait 15 minutes");
const BUSY: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many requests, try again");
const BROKEN: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "the password could not be read");
const BAD_REQUEST: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "the request is not valid");
const BAD_EMAIL: Denied = (StatusCode::BAD_REQUEST, "this is not an email address");
const BAD_PASSWORD: Denied = (StatusCode::BAD_REQUEST, "the password needs 12 to 256 characters");
const BAD_LINK: Denied = (StatusCode::BAD_REQUEST, "this link was used or is too old: ask for another");
const NO_OWNER: Denied = (StatusCode::CONFLICT, "this cluster has no owner");
const NO_MAIL: Denied = (StatusCode::NOT_IMPLEMENTED, "this server sends no email: run `synapse reset-password` on its machine");

static NOBODY: LazyLock<String> = LazyLock::new(|| hash("nobody").unwrap_or_default());

/// Counts the attempts of each key in a window that starts with the first one.
#[derive(Default)]
struct Attempts(Mutex<HashMap<String, (Instant, usize)>>);

impl Attempts {
    fn take(&self, key: String, limit: usize, now: Instant) -> bool {
        let mut held = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (since, count) = held.entry(key).or_insert((now, 0));

        if now.saturating_duration_since(*since) >= WINDOW {
            (*since, *count) = (now, 0);
        }

        *count += 1;

        *count <= limit
    }

    fn clear(&self, key: &str) {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(key);
    }

    fn forget_old(&self, now: Instant) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|_, (since, _)| now.saturating_duration_since(*since) < WINDOW);
    }
}

pub struct Accounts {
    attempts: Attempts,
    hashes: Semaphore,
    mail: Option<Mail>,
    local_key: Option<String>,
}

impl Accounts {
    pub fn new(mail: Option<Mail>, local_key: Option<String>) -> Self {
        Self {
            attempts: Attempts::default(),
            hashes: Semaphore::new(HASHES),
            mail,
            local_key,
        }
    }

    pub fn forget_old(&self) {
        self.attempts.forget_old(Instant::now());
    }

    fn limit(&self, action: &str, who: Option<impl std::fmt::Display>, limit: usize) -> Result<(), Denied> {
        let allowed = who.is_none_or(|who| self.attempts.take(format!("{action} {who}"), limit, Instant::now()));

        allowed.then_some(()).ok_or(TOO_MANY)
    }

    /// Hashing takes much memory and time on purpose, so few run at once.
    async fn slowly<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Result<T, Denied> {
        let _turn = tokio::time::timeout(HASH_WAIT, self.hashes.acquire()).await.map_err(|_| BUSY)?.map_err(|_| BUSY)?;

        tokio::task::spawn_blocking(work).await.map_err(|_| BROKEN)
    }

    async fn hash(&self, password: String) -> Result<String, Denied> {
        self.slowly(move || hash(&password)).await?.ok_or(BROKEN)
    }

    async fn matches(&self, password: String, hash: String) -> Result<bool, Denied> {
        self.slowly(move || matches(&password, &hash)).await
    }
}

fn hash(password: &str) -> Option<String> {
    let salt = SaltString::generate(&mut OsRng);

    Argon2::default().hash_password(password.as_bytes(), &salt).ok().map(|hash| hash.to_string())
}

fn matches(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| Argon2::default().verify_password(password.as_bytes(), &hash).is_ok())
}

/// Writes a new key that only the user of the server can read.
pub fn write_local_key(path: &Path) -> Option<String> {
    let key = cluster::random();

    let written = path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| auth::write_private(path, key.as_bytes()));

    match written {
        Ok(()) => Some(key),
        Err(error) => {
            eprintln!("`synapse reset-password` will not work: {}: {error}", path.display());

            None
        }
    }
}

fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T, Denied> {
    serde_json::from_slice(body).map_err(|_| BAD_REQUEST)
}

fn new_password(password: String) -> Result<String, Denied> {
    valid_password(&password).then_some(password).ok_or(BAD_PASSWORD)
}

fn new_owner(body: &[u8]) -> Result<Credentials, Denied> {
    let owner: Credentials = read(body)?;

    Ok(Credentials {
        email: cluster::email(&owner.email).ok_or(BAD_EMAIL)?,
        password: new_password(owner.password)?,
    })
}

/// Checks the password of an email. It takes the same time when nobody has that email.
async fn check(app: &Shared, email: &str, password: String) -> Result<(String, Owner), Denied> {
    app.accounts.limit("login", Some(email), EMAIL_LOGINS)?;

    let found = app.registry.find(email);
    let hash = found.as_ref().map_or_else(|| NOBODY.clone(), |(_, owner)| owner.password.clone());
    let right = app.accounts.matches(password, hash).await?;
    let found = found.filter(|_| right).ok_or(BAD_LOGIN)?;

    app.accounts.attempts.clear(&format!("login {email}"));

    Ok(found)
}

async fn set_password(app: &Shared, cluster: &str, password: String) -> Result<StatusCode, Denied> {
    let password = app.accounts.hash(password).await?;

    app.registry.set_password(cluster, password).await?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn create(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ClusterInfo>, Denied> {
    let request = new_owner(&body)?;

    app.accounts.limit("login", caller.address, ADDRESS_LOGINS)?;

    match app.registry.owner(&caller.cluster) {
        Some(owner) if owner.email == request.email => {
            check(&app, &request.email, request.password).await.map_err(|denied| match denied {
                BAD_LOGIN => OWNED,
                denied => denied,
            })?;
        }
        Some(_) => return Err(OWNED),
        None if !bearer(&headers).is_some_and(cluster::valid_admin) => return Err(OWNED),
        None => {
            let owner = Owner {
                email: request.email,
                password: app.accounts.hash(request.password).await?,
                join_token: caller.join_token.clone(),
            };

            app.registry.create(&caller.cluster, owner, caller.address).await?;
        }
    }

    app.journal.saved().await?;

    Ok(crate::nodes::cluster(State(app), Extension(caller)).await)
}

pub async fn sign_in(
    State(app): State<App>,
    Extension(Visitor(address)): Extension<Visitor>,
    body: Bytes,
) -> Result<Json<SessionInfo>, Denied> {
    let request: Credentials = read(&body)?;
    let email = cluster::email(&request.email).ok_or(BAD_LOGIN)?;

    app.accounts.limit("login", address, ADDRESS_LOGINS)?;

    let (cluster, owner) = check(&app, &email, request.password).await?;
    let token = app.registry.open_session(&cluster, &owner.password).await?;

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
    let password = new_password(request.password)?;
    let owner = app.registry.owner(&caller.cluster).ok_or(NO_OWNER)?;

    check(&app, &owner.email, request.current).await.map_err(|denied| match denied {
        BAD_LOGIN => (StatusCode::FORBIDDEN, "the current password is wrong"),
        denied => denied,
    })?;

    set_password(&app, &caller.cluster, password).await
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
    let mail = app.accounts.mail.clone().ok_or(NO_MAIL)?;
    let request: Forgotten = read(&body)?;
    let email = cluster::email(&request.email).ok_or(BAD_EMAIL)?;

    app.accounts.limit("recovery", address, ADDRESS_RECOVERIES)?;

    if app.accounts.limit("recovery", Some(&email), EMAIL_RECOVERIES).is_err() {
        return Ok(StatusCode::ACCEPTED);
    }

    tokio::task::spawn_blocking(move || {
        let Some((cluster, _)) = app.registry.find(&email) else {
            return;
        };

        let token = app.registry.open_recovery(&cluster, identity::now());

        if let Err(error) = mail.recover(&email, &token) {
            eprintln!("a recovery email was not sent: {error}");
        }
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
    let password = new_password(request.password)?;

    app.accounts.limit("reset", address, ADDRESS_RECOVERIES)?;

    let cluster = app.registry.take_recovery(&request.token, identity::now()).ok_or(BAD_LINK)?;

    set_password(&app, &cluster, password).await
}

/// Resets a password for whoever can read the key file of the server.
pub async fn reset_here(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Denied> {
    let given = headers.get(cluster::LOCAL_HEADER).map(|key| Sha256::digest(key.as_bytes()));
    let right = app.accounts.local_key.as_ref().map(Sha256::digest);

    if right.is_none() || given != right {
        return Err((StatusCode::FORBIDDEN, "only the machine of the server can do this"));
    }

    let request = new_owner(&body)?;
    let (cluster, _) = app.registry.find(&request.email).ok_or((StatusCode::NOT_FOUND, "no cluster has this email"))?;

    app.accounts.attempts.clear(&format!("login {}", request.email));

    set_password(&app, &cluster, request.password).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_kept_as_an_argon2id_hash() {
        let hash = hash("correct horse battery").unwrap();

        assert!(hash.starts_with("$argon2id$"));
        assert!(matches("correct horse battery", &hash));
        assert!(!matches("correct horse batterY", &hash));
        assert!(!matches("anything", ""));
    }

    #[test]
    fn attempts_come_back_after_the_window() {
        let attempts = Attempts::default();
        let now = Instant::now();
        let take = |at| attempts.take("ana".into(), 2, at);

        assert_eq!([take(now), take(now), take(now)], [true, true, false]);
        assert!(take(now + WINDOW));

        attempts.forget_old(now + WINDOW * 2);

        assert!(attempts.0.lock().unwrap().is_empty());
    }
}
