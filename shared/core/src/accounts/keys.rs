use std::collections::BTreeMap;
use std::net::IpAddr;

use http::StatusCode;
use synapse_protocol::identity;

use super::registry::{Node, Registry, FORGET_KEY_SECS};
use super::{BAD_NODE, REVOKED};
use crate::journal::Change;
use crate::limits::Denied;
use crate::nodes::Rules;

const CLUSTER_KEYS: usize = 500;
const TOTAL_KEYS: usize = 20_000;
const REFRESH_KEY_SECS: u64 = 24 * 3600;
pub(crate) const ADDRESS_KEYS: usize = 500;

const KEY_NOT_SAVED: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "could not save the node registry");

impl Registry {
    pub fn revoked(&self, cluster: &str, key: &str) -> Option<bool> {
        self.lock().clusters.get(cluster)?.get(key).map(|node| node.revoked)
    }

    pub async fn admit(&self, cluster: &str, key: &str, joining: bool, address: Option<IpAddr>) -> Result<(), Denied> {
        if !self.add_key(cluster, key, joining, address)? {
            return Ok(());
        }

        self.save().await.map_err(|_| KEY_NOT_SAVED)
    }

    /// Answers whether the registry changed.
    fn add_key(&self, cluster: &str, key: &str, joining: bool, address: Option<IpAddr>) -> Result<bool, Denied> {
        let mut nodes = self.lock();
        let now = identity::now();

        let node = if let Some(node) = nodes.clusters.get_mut(cluster).and_then(|keys| keys.get_mut(key)) {
            if node.revoked {
                return Err(REVOKED);
            }

            if now.saturating_sub(node.seen) < REFRESH_KEY_SECS {
                return Ok(false);
            }

            node.seen = now;

            node.clone()
        } else {
            if !joining {
                return Err(BAD_NODE);
            }

            let mut joins = self.newcomers.joins.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

            if address.is_some_and(|address| joins.full(address, now, ADDRESS_KEYS)) {
                return Err((StatusCode::TOO_MANY_REQUESTS, "too many new node keys from this address today"));
            }

            nodes.forget_old(now);
            self.journal.record(|| Change::ForgetNodes {
                before: now.saturating_sub(FORGET_KEY_SECS),
            });

            let known = nodes.clusters.get(cluster).map_or(0, BTreeMap::len);
            let total: usize = nodes.clusters.values().map(BTreeMap::len).sum();

            if known >= CLUSTER_KEYS || total >= TOTAL_KEYS {
                return Err((StatusCode::TOO_MANY_REQUESTS, "too many node keys"));
            }

            if let Some(address) = address {
                *joins.counts.entry(address).or_default() += 1;
            }

            let node = Node {
                revoked: false,
                rules: Rules::default(),
                seen: now,
            };

            nodes.clusters.entry(cluster.to_string()).or_default().insert(key.to_string(), node.clone());

            node
        };

        self.record(cluster, key, &node);

        Ok(true)
    }

    pub fn rules(&self, cluster: &str, key: &str) -> Rules {
        self.lock().clusters.get(cluster).and_then(|keys| keys.get(key)).map_or_else(Rules::default, |node| node.rules.clone())
    }

    /// The rules of a node that may still join, after a restart of the server.
    pub fn admitted(&self, cluster: &str, key: &str) -> Option<Rules> {
        self.lock().clusters.get(cluster)?.get(key).filter(|node| !node.revoked).map(|node| node.rules.clone())
    }

    pub async fn revoke(&self, cluster: &str, prefix: &str) -> Result<String, Denied> {
        let key = self.change(cluster, prefix, |node| {
            node.revoked = true;
            node.seen = identity::now();
        })?;

        self.save().await.map_err(|_| KEY_NOT_SAVED)?;

        Ok(key)
    }

    /// Changes what the owner of the cluster decided about a node, and answers its key.
    pub async fn rule(&self, cluster: &str, prefix: &str, edit: impl FnOnce(&mut Rules)) -> Result<String, Denied> {
        let key = self.change(cluster, prefix, |node| edit(&mut node.rules))?;

        self.save().await.map_err(|_| KEY_NOT_SAVED)?;

        Ok(key)
    }

    /// Changes the only node whose key starts with `prefix`, and returns its key.
    fn change(&self, cluster: &str, prefix: &str, edit: impl FnOnce(&mut Node)) -> Result<String, Denied> {
        let mut nodes = self.lock();
        let missing: Denied = (StatusCode::NOT_FOUND, "no single node has this key");
        let keys = nodes.clusters.get_mut(cluster).ok_or(missing)?;
        let matches: Vec<String> = keys.keys().filter(|key| key.starts_with(prefix)).cloned().collect();

        let [key] = matches.as_slice() else {
            return Err(missing);
        };

        let node = keys.get_mut(key).ok_or(missing)?;

        edit(node);
        self.record(cluster, key, node);

        Ok(key.clone())
    }

    pub(crate) fn record(&self, cluster: &str, key: &str, node: &Node) {
        self.journal.record(|| Change::Node {
            cluster: cluster.to_string(),
            key: key.to_string(),
            revoked: node.revoked,
            drained: node.rules.drained,
            limits: node.rules.saved_limits(),
            installs: node.rules.saved_installs(),
            seen: node.seen,
        });
    }
}
