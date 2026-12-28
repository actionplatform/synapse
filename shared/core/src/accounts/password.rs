use std::collections::HashMap;
use std::fmt::Display;
use std::fs;
use std::future::Future;
use std::net::IpAddr;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use http::StatusCode;
use sha2::{Digest, Sha256};
use synapse_protocol::cluster::{self, valid_password};
use synapse_protocol::{identity, Credentials};
use tokio::sync::Semaphore;

use super::registry::{write_private, Owner, Registry};
use super::{BAD_LOGIN, EMAIL_TAKEN, NO_OWNER, OWNED};
use crate::limits::Denied;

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
const BAD_EMAIL: Denied = (StatusCode::BAD_REQUEST, "this is not an email address");
const BAD_PASSWORD: Denied = (StatusCode::BAD_REQUEST, "the password needs 12 to 256 characters");
const WRONG_PASSWORD: Denied = (StatusCode::FORBIDDEN, "the current password is wrong");
const BAD_LINK: Denied = (StatusCode::BAD_REQUEST, "this link was used or is too old: ask for another");
const NOT_HERE: Denied = (StatusCode::FORBIDDEN, "only the machine of the server can do this");
const NO_EMAIL: Denied = (StatusCode::NOT_FOUND, "no cluster has this email");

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

/// Who may sign in, create a cluster and change a password, and how often each one may try.
pub struct Accounts {
    attempts: Attempts,
    hashes: Semaphore,
    local_key: Option<String>,
}

impl Accounts {
    pub fn new(local_key: Option<String>) -> Self {
        Self {
            attempts: Attempts::default(),
            hashes: Semaphore::new(HASHES),
            local_key,
        }
    }

    pub fn forget_old(&self) {
        self.attempts.forget_old(Instant::now());
    }

    fn limit(&self, action: &str, who: Option<impl Display>, limit: usize) -> Result<(), Denied> {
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

    /// Checks the password of an email. It takes the same time when nobody has that email.
    async fn check(&self, registry: &Registry, email: &str, password: String) -> Result<(String, Owner), Denied> {
        self.limit("login", Some(email), EMAIL_LOGINS)?;

        let found = registry.find(email);
        let hash = found.as_ref().map_or_else(|| NOBODY.clone(), |(_, owner)| owner.password.clone());
        let right = self.matches(password, hash).await?;
        let found = found.filter(|_| right).ok_or(BAD_LOGIN)?;

        self.attempts.clear(&format!("login {email}"));

        Ok(found)
    }

    async fn set_password(&self, registry: &Registry, cluster: &str, password: String) -> Result<(), Denied> {
        let password = self.hash(password).await?;

        registry.set_password(cluster, password).await
    }

    /// Creates a cluster with its owner, or lets the owner in again. Only the admin token creates one. `elsewhere` tells whether
    /// another server has a cluster for an email.
    pub async fn create(
        &self,
        registry: &Registry,
        (cluster, join_token): (&str, &str),
        owner: Credentials,
        admin: bool,
        address: Option<IpAddr>,
        elsewhere: impl Future<Output = Result<bool, Denied>> + Send,
    ) -> Result<(), Denied> {
        let owner = new_owner(owner)?;

        self.limit("login", address, ADDRESS_LOGINS)?;

        match registry.owner(cluster) {
            Some(known) if known.email == owner.email => {
                self.check(registry, &owner.email, owner.password).await.map(|_| ()).map_err(|denied| match denied {
                    BAD_LOGIN => OWNED,
                    denied => denied,
                })
            }
            Some(_) => Err(OWNED),
            None if !admin => Err(OWNED),
            None => {
                let owner = Owner {
                    email: owner.email,
                    password: self.hash(owner.password).await?,
                    join_token: join_token.to_string(),
                };

                if elsewhere.await? {
                    return Err(EMAIL_TAKEN);
                }

                registry.create(cluster, owner, address).await
            }
        }
    }

    /// Opens a session and answers its token.
    pub async fn sign_in(&self, registry: &Registry, given: Credentials, address: Option<IpAddr>) -> Result<String, Denied> {
        let email = cluster::email(&given.email).ok_or(BAD_LOGIN)?;

        self.limit("login", address, ADDRESS_LOGINS)?;

        let (cluster, owner) = self.check(registry, &email, given.password).await?;

        registry.open_session(&cluster, &owner.password).await
    }

    pub async fn change(&self, registry: &Registry, cluster: &str, current: String, new: String) -> Result<(), Denied> {
        let password = new_password(new)?;
        let owner = registry.owner(cluster).ok_or(NO_OWNER)?;

        self.check(registry, &owner.email, current).await.map_err(|denied| match denied {
            BAD_LOGIN => WRONG_PASSWORD,
            denied => denied,
        })?;

        self.set_password(registry, cluster, password).await
    }

    /// The email to send a recovery to, or nothing when it got too many. The caller learns nothing about either.
    pub fn forgot(&self, email: &str, address: Option<IpAddr>) -> Result<Option<String>, Denied> {
        let email = cluster::email(email).ok_or(BAD_EMAIL)?;

        self.limit("recovery", address, ADDRESS_RECOVERIES)?;

        Ok(self.limit("recovery", Some(&email), EMAIL_RECOVERIES).is_ok().then_some(email))
    }

    pub async fn reset(&self, registry: &Registry, token: &str, password: String, address: Option<IpAddr>) -> Result<(), Denied> {
        let password = new_password(password)?;

        self.limit("reset", address, ADDRESS_RECOVERIES)?;

        let cluster = registry.take_recovery(token, identity::now()).ok_or(BAD_LINK)?;

        self.set_password(registry, &cluster, password).await
    }

    /// Whether the caller read the key file of the server.
    pub fn check_local_key(&self, given: Option<&[u8]>) -> Result<(), Denied> {
        let right = self.local_key.as_ref().map(Sha256::digest);

        if right.is_none() || given.map(Sha256::digest) != right {
            return Err(NOT_HERE);
        }

        Ok(())
    }

    /// Resets a password for whoever can read the key file of the server.
    pub async fn reset_here(&self, registry: &Registry, owner: Credentials) -> Result<(), Denied> {
        let owner = new_owner(owner)?;
        let (cluster, _) = registry.find(&owner.email).ok_or(NO_EMAIL)?;

        self.attempts.clear(&format!("login {}", owner.email));

        self.set_password(registry, &cluster, owner.password).await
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

    let written = path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| write_private(path, key.as_bytes()));

    match written {
        Ok(()) => Some(key),
        Err(error) => {
            tracing::warn!("`synapse reset-password` will not work: {}: {error}", path.display());

            None
        }
    }
}

fn new_password(password: String) -> Result<String, Denied> {
    valid_password(&password).then_some(password).ok_or(BAD_PASSWORD)
}

/// The email address and the password of a new owner, once they follow the rules.
pub fn new_owner(owner: Credentials) -> Result<Credentials, Denied> {
    Ok(Credentials {
        email: cluster::email(&owner.email).ok_or(BAD_EMAIL)?,
        password: new_password(owner.password)?,
    })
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
