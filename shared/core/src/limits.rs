use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::StatusCode;
use synapse_protocol::GRACE_SECS;

pub type Denied = (StatusCode, &'static str);
pub type Refused = (StatusCode, String);

pub fn refused((status, reason): Denied) -> Refused {
    (status, reason.to_string())
}

pub const MIB: u64 = 1 << 20;
/// The longest name of anything a cluster keeps.
pub(crate) const MAX_NAME: usize = 255;

#[derive(Clone, Debug)]
pub struct Limits {
    pub upload_bytes: u64,
    pub inflight_bytes: u64,
    pub cluster_bytes: u64,
    pub total_bytes: u64,
    pub cluster_nodes: usize,
    pub total_nodes: usize,
    pub cluster_jobs: usize,
    pub cluster_tasks: usize,
    pub total_tasks: usize,
    pub address_requests: u32,
    pub cluster_requests: u32,
    /// Connections open at the same time. Zero for no limit.
    pub connections: usize,
    pub dashboards: Vec<IpAddr>,
    pub retention: Duration,
    /// How long the tasks of a finished job stay in memory after somebody used them, when a database has them.
    pub rest: Duration,
    pub grace: Duration,
    pub retry_delay: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            upload_bytes: 64 * MIB,
            inflight_bytes: 256 * MIB,
            cluster_bytes: 256 * MIB,
            total_bytes: 1024 * MIB,
            cluster_nodes: 50,
            total_nodes: 2000,
            cluster_jobs: 100,
            cluster_tasks: 2000,
            total_tasks: 50_000,
            address_requests: 12_000,
            cluster_requests: 60_000,
            connections: 10_000,
            dashboards: Vec::new(),
            retention: Duration::from_secs(24 * 3600),
            rest: Duration::from_secs(300),
            grace: Duration::from_secs(GRACE_SECS),
            retry_delay: Duration::from_secs(2),
        }
    }
}

#[derive(Default)]
struct Reserved {
    total: u64,
    clusters: HashMap<String, u64>,
    addresses: HashMap<IpAddr, u64>,
}

fn give_back<K: Eq + std::hash::Hash>(held: &mut HashMap<K, u64>, key: &K, bytes: u64) {
    let Some(left) = held.get_mut(key) else {
        return;
    };

    *left = left.saturating_sub(bytes);

    if *left == 0 {
        held.remove(key);
    }
}

#[derive(Clone, Default)]
pub struct Uploads(Arc<Mutex<Reserved>>);

pub struct Reservation {
    uploads: Uploads,
    cluster: String,
    address: Option<IpAddr>,
    bytes: u64,
}

impl Uploads {
    fn lock(&self) -> std::sync::MutexGuard<'_, Reserved> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Takes room for a request body. Neither one cluster nor one address can hold more than its share.
    pub fn reserve(&self, limits: &Limits, cluster: &str, address: Option<IpAddr>, bytes: u64) -> Result<Reservation, Denied> {
        let mut reserved = self.lock();
        let by_cluster = reserved.clusters.get(cluster).copied().unwrap_or(0);
        let by_address = address.and_then(|address| reserved.addresses.get(&address).copied()).unwrap_or(0);
        let held = by_cluster.max(by_address);
        let share = (limits.inflight_bytes / 2).max(limits.upload_bytes);

        if held + bytes > share || reserved.total + bytes > limits.inflight_bytes.max(limits.upload_bytes) {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "too many uploads in progress, try again"));
        }

        reserved.total += bytes;

        if bytes > 0 {
            *reserved.clusters.entry(cluster.to_string()).or_default() += bytes;

            if let Some(address) = address {
                *reserved.addresses.entry(address).or_default() += bytes;
            }
        }

        Ok(Reservation {
            uploads: self.clone(),
            cluster: cluster.to_string(),
            address,
            bytes,
        })
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut reserved = self.uploads.lock();
        reserved.total -= self.bytes;

        give_back(&mut reserved.clusters, &self.cluster, self.bytes);

        if let Some(address) = &self.address {
            give_back(&mut reserved.addresses, address, self.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_cluster_cannot_take_every_upload_slot() {
        let limits = Limits {
            upload_bytes: 10,
            inflight_bytes: 40,
            ..Limits::default()
        };
        let uploads = Uploads::default();

        let first = uploads.reserve(&limits, "a", None, 10).unwrap();
        let _second = uploads.reserve(&limits, "a", None, 10).unwrap();

        assert!(uploads.reserve(&limits, "a", None, 1).is_err());

        let _other = uploads.reserve(&limits, "b", None, 20).unwrap();

        assert!(uploads.reserve(&limits, "c", None, 1).is_err());

        drop(first);

        assert!(uploads.reserve(&limits, "c", None, 10).is_ok());
    }

    #[test]
    fn one_address_cannot_take_every_upload_slot_with_many_clusters() {
        let limits = Limits {
            upload_bytes: 10,
            inflight_bytes: 40,
            ..Limits::default()
        };
        let uploads = Uploads::default();
        let address = |last| Some(IpAddr::from([1, 1, 1, last]));

        let first = uploads.reserve(&limits, "a", address(1), 10).unwrap();
        let _second = uploads.reserve(&limits, "b", address(1), 10).unwrap();

        assert!(uploads.reserve(&limits, "c", address(1), 1).is_err());
        assert!(uploads.reserve(&limits, "c", address(1), 0).is_ok());
        assert!(uploads.reserve(&limits, "c", address(2), 20).is_ok());

        drop(first);

        assert!(uploads.reserve(&limits, "c", address(1), 10).is_ok());
    }
}
