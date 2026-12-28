use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use http::StatusCode;
use serde::{Deserialize, Serialize};
use synapse_protocol::identity;

use super::sessions::Share;
use super::{EMAIL_TAKEN, OWNED};
use crate::journal::{Change, Journal};
use crate::limits::Denied;
use crate::nodes::Rules;

pub(crate) const FORGET_KEY_SECS: u64 = 30 * 24 * 3600;
pub(crate) const DAY_SECS: u64 = 24 * 3600;
pub(crate) const ADDRESS_CLUSTERS: usize = 100;
const TOTAL_CLUSTERS: usize = 20_000;

pub(crate) const NOT_SAVED: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "could not save the cluster");

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Node {
    pub(crate) revoked: bool,
    #[serde(flatten)]
    pub(crate) rules: Rules,
    pub(crate) seen: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Owner {
    pub email: String,
    /// An argon2id hash.
    pub password: String,
    pub join_token: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    pub(crate) cluster: String,
    pub(crate) expires: u64,
}

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Nodes {
    #[serde(default)]
    pub(crate) clusters: BTreeMap<String, BTreeMap<String, Node>>,
    /// Every cluster of the server and its owner. Clusters older than the owners have none.
    #[serde(default)]
    pub(crate) owners: BTreeMap<String, Option<Owner>>,
    /// The open sessions by the digest of their token.
    #[serde(default)]
    pub(crate) sessions: BTreeMap<String, Session>,
    /// The cluster of each owner by email.
    #[serde(skip)]
    emails: HashMap<String, String>,
}

impl Nodes {
    fn adopt(&mut self) {
        for cluster in self.clusters.keys() {
            self.owners.entry(cluster.clone()).or_default();
        }

        for (cluster, owner) in &self.owners {
            if let Some(owner) = owner {
                self.emails.entry(owner.email.clone()).or_insert_with(|| cluster.clone());
            }
        }
    }

    fn own(&mut self, cluster: String, owner: Option<Owner>) {
        if let Some(owner) = &owner {
            self.emails.entry(owner.email.clone()).or_insert_with(|| cluster.clone());
        }

        self.owners.insert(cluster, owner);
    }

    pub(crate) fn forget_old(&mut self, now: u64) {
        for nodes in self.clusters.values_mut() {
            nodes.retain(|_, node| now.saturating_sub(node.seen) < FORGET_KEY_SECS);
        }

        self.clusters.retain(|_, nodes| !nodes.is_empty());
    }
}

struct File {
    pub(crate) path: PathBuf,
    turn: Mutex<()>,
}

impl File {
    /// Writes what the registry holds when its turn comes, so the last file is never an older one.
    pub(crate) fn write(&self, nodes: &Mutex<Nodes>) -> std::io::Result<()> {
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
    pub(crate) journal: Journal,
    pub(crate) nodes: Arc<Mutex<Nodes>>,
    pub(crate) newcomers: Newcomers,
    pub(crate) recoveries: Mutex<HashMap<String, Session>>,
    pub(crate) shares: Mutex<HashMap<String, Share>>,
}

/// The node keys and the clusters that each address added today. Registries of one process may share them.
#[derive(Clone, Default)]
pub struct Newcomers {
    pub(crate) joins: Arc<Mutex<Daily>>,
    creations: Arc<Mutex<Daily>>,
}

/// What each address added since `since`.
#[derive(Default)]
pub(crate) struct Daily {
    since: u64,
    pub(crate) counts: HashMap<IpAddr, usize>,
}

impl Daily {
    pub(crate) fn full(&mut self, address: IpAddr, now: u64, limit: usize) -> bool {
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
            newcomers: Newcomers::default(),
            recoveries: Mutex::default(),
            shares: Mutex::default(),
        })
    }

    pub fn durable(journal: Journal) -> Self {
        Self::counting(journal, Newcomers::default())
    }

    /// An empty registry that counts what each address adds together with others.
    pub fn counting(journal: Journal, newcomers: Newcomers) -> Self {
        Self {
            file: None,
            journal,
            nodes: Arc::default(),
            newcomers,
            recoveries: Mutex::default(),
            shares: Mutex::default(),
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

    pub fn restore(&self, cluster: String, key: String, revoked: bool, rules: Rules, seen: u64) {
        self.lock().clusters.entry(cluster).or_default().insert(
            key,
            Node {
                revoked,
                rules,
                seen,
            },
        );
    }

    pub fn restore_cluster(&self, cluster: String, owner: Option<Owner>) {
        self.lock().own(cluster, owner);
    }

    pub fn restore_session(&self, cluster: String, id: String, expires: u64) {
        self.lock().sessions.insert(id, Session { cluster, expires });
    }

    pub(crate) fn record_cluster(&self, cluster: &str, owner: Option<&Owner>) {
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

    pub fn exists(&self, cluster: &str) -> bool {
        self.lock().owners.contains_key(cluster)
    }

    pub fn owner(&self, cluster: &str) -> Option<Owner> {
        self.lock().owners.get(cluster).cloned().flatten()
    }

    pub fn find(&self, email: &str) -> Option<(String, Owner)> {
        let nodes = self.lock();
        let cluster = nodes.emails.get(email)?;
        let owner = nodes.owners.get(cluster)?.clone()?;

        Some((cluster.clone(), owner))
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

        if nodes.emails.contains_key(&owner.email) {
            return Err(EMAIL_TAKEN);
        }

        if known.is_none() {
            let mut creations = self.newcomers.creations.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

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
        nodes.own(cluster.to_string(), Some(owner));

        Ok(())
    }

    /// Takes back an owner that could not be saved.
    pub fn disown(&self, cluster: &str, known: bool) {
        let mut nodes = self.lock();

        nodes.emails.retain(|_, of| of != cluster);

        if known {
            nodes.owners.insert(cluster.to_string(), None);
        } else {
            nodes.owners.remove(cluster);
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Nodes> {
        self.nodes.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Writes the file away from the threads that serve requests. The write goes on when the caller gives up.
    pub(crate) async fn save(&self) -> std::io::Result<()> {
        let Some(file) = self.file.clone() else {
            return Ok(());
        };

        let nodes = self.nodes.clone();

        tokio::task::spawn_blocking(move || file.write(&nodes)).await?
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
