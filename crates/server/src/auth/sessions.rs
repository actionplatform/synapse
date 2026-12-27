use std::collections::HashMap;
use std::sync::MutexGuard;

use sha2::{Digest, Sha256};
use synapse_protocol::{cluster, identity};

use super::registry::{Registry, Session, DAY_SECS, NOT_SAVED};
use super::BAD_LOGIN;
use crate::journal::Change;
use crate::limits::Denied;

const CLUSTER_SESSIONS: usize = 100;
pub(super) const RECOVERY_SECS: u64 = 30 * 60;
pub const SESSION_SECS: u64 = 7 * DAY_SECS;

pub(super) fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

impl Registry {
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
    pub(super) fn session(&self, token: &str) -> Option<(String, String)> {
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

    pub(super) fn recoveries(&self) -> MutexGuard<'_, HashMap<String, Session>> {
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
}
