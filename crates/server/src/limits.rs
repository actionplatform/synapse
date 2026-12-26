use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use synapse_protocol::GRACE_SECS;

pub type Denied = (StatusCode, &'static str);

pub const MIB: u64 = 1 << 20;
pub const JSON_BYTES: u64 = MIB;
pub const REGISTER_BYTES: u64 = 16 << 10;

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
    pub retention: Duration,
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
            retention: Duration::from_secs(24 * 3600),
            grace: Duration::from_secs(GRACE_SECS),
            retry_delay: Duration::from_secs(2),
        }
    }
}

#[derive(Default)]
struct Reserved {
    total: u64,
    clusters: HashMap<String, u64>,
}

#[derive(Clone, Default)]
pub struct Uploads(Arc<Mutex<Reserved>>);

pub struct Reservation {
    uploads: Uploads,
    cluster: String,
    bytes: u64,
}

impl Uploads {
    fn lock(&self) -> std::sync::MutexGuard<'_, Reserved> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn reserve(&self, limits: &Limits, cluster: &str, bytes: u64) -> Result<Reservation, Denied> {
        let mut reserved = self.lock();
        let held = reserved.clusters.get(cluster).copied().unwrap_or(0);
        let share = (limits.inflight_bytes / 2).max(limits.upload_bytes);

        if held + bytes > share || reserved.total + bytes > limits.inflight_bytes.max(limits.upload_bytes) {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "too many uploads in progress, try again"));
        }

        reserved.total += bytes;

        if bytes > 0 {
            reserved.clusters.insert(cluster.to_string(), held + bytes);
        }

        Ok(Reservation {
            uploads: self.clone(),
            cluster: cluster.to_string(),
            bytes,
        })
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut reserved = self.uploads.lock();
        reserved.total -= self.bytes;

        let left = reserved.clusters.get(&self.cluster).map_or(0, |held| held - self.bytes);

        if left == 0 {
            reserved.clusters.remove(&self.cluster);
        } else {
            reserved.clusters.insert(self.cluster.clone(), left);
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

        let first = uploads.reserve(&limits, "a", 10).unwrap();
        let _second = uploads.reserve(&limits, "a", 10).unwrap();

        assert!(uploads.reserve(&limits, "a", 1).is_err());

        let _other = uploads.reserve(&limits, "b", 20).unwrap();

        assert!(uploads.reserve(&limits, "c", 1).is_err());

        drop(first);

        assert!(uploads.reserve(&limits, "c", 10).is_ok());
    }
}
