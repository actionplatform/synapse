use std::collections::HashMap;
use std::sync::MutexGuard;

use sha2::{Digest, Sha256};
use synapse_protocol::{cluster, identity};

use super::registry::{Registry, Session, DAY_SECS, NOT_SAVED};
use super::{BAD_CODE, BAD_LOGIN};
use crate::journal::Change;
use crate::limits::Denied;

const CLUSTER_SESSIONS: usize = 100;
pub(crate) const RECOVERY_SECS: u64 = 30 * 60;
pub const SHARE_SECS: u64 = 60;
pub const SESSION_SECS: u64 = 7 * DAY_SECS;

pub fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

/// A code that works once. It starts as the id of its cluster does, which tells where its cluster is.
fn code(cluster: &str) -> String {
    let start = cluster.get(..1).unwrap_or_default();

    format!("{start}{}", &cluster::random()[start.len()..])
}

/// A session that waits for the application that holds the secret of the digest.
pub(crate) struct Share {
    cluster: String,
    secret: String,
    expires: u64,
}

impl Registry {
    /// Signs in with the password that was just checked. It fails when that password changed in the meantime.
    pub async fn open_session(&self, cluster: &str, password: &str) -> Result<String, Denied> {
        self.keep_session(cluster, password, cluster::create_session()).await
    }

    async fn keep_session(&self, cluster: &str, password: &str, token: String) -> Result<String, Denied> {
        self.add_session(cluster, password, &token)?;

        self.save().await.map_err(|_| NOT_SAVED)?;

        Ok(token)
    }

    fn add_session(&self, cluster: &str, password: &str, token: &str) -> Result<(), Denied> {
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

        let id = digest(token);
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

        Ok(())
    }

    fn shares(&self) -> MutexGuard<'_, HashMap<String, Share>> {
        self.shares.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Offers a session to whoever holds the secret of this digest. It replaces the previous offer of the cluster.
    pub fn share_session(&self, cluster: &str, secret: String, now: u64) -> String {
        let code = code(cluster);
        let mut shares = self.shares();

        shares.retain(|_, share| share.cluster != cluster && share.expires > now);
        shares.insert(
            digest(&code),
            Share {
                cluster: cluster.to_string(),
                secret,
                expires: now + SHARE_SECS,
            },
        );

        code
    }

    /// Opens the session of a code, which works once. A wrong secret spends the code.
    pub async fn claim_session(&self, code: &str, secret: &str, now: u64) -> Result<String, Denied> {
        let share = self.shares().remove(&digest(code)).ok_or(BAD_CODE)?;

        if share.expires <= now || share.secret != digest(secret) {
            return Err(BAD_CODE);
        }

        let owner = self.owner(&share.cluster).ok_or(BAD_CODE)?;

        self.keep_session(&share.cluster, &owner.password, cluster::create_application_session()).await
    }

    /// The cluster and the join token a session opens.
    pub fn session(&self, token: &str) -> Option<(String, String)> {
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
        self.shares().retain(|_, share| share.cluster != cluster);

        Ok(())
    }

    pub(crate) fn recoveries(&self) -> MutexGuard<'_, HashMap<String, Session>> {
        self.recoveries.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Starts a recovery, which replaces the previous one of the cluster.
    pub fn open_recovery(&self, cluster: &str, now: u64) -> String {
        let token = code(cluster);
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
}
