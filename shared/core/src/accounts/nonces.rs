use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use http::StatusCode;
use sha2::{Digest, Sha256};
use synapse_protocol::identity::MAX_SKEW_SECS;

use crate::limits::Denied;

const LIMITS: Limits = Limits {
    total: 2_000_000,
    share: 1_000_000,
    reserve: 5_000,
};

const REPEATED: Denied = (StatusCode::UNAUTHORIZED, "this request was already received");
const FULL: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many requests, try again");

struct Limits {
    total: usize,
    /// The most that one cluster holds.
    share: usize,
    /// What a cluster may hold even when the total is reached, so that a busy one does not stop the others.
    reserve: usize,
}

#[derive(Default)]
struct Moment {
    nonces: HashSet<[u8; 16]>,
    clusters: HashMap<String, usize>,
}

#[derive(Default)]
struct Seen {
    /// By the time that was signed with the nonces.
    moments: BTreeMap<u64, Moment>,
    clusters: HashMap<String, usize>,
    total: usize,
}

/// The nonces of the signatures that are still valid.
#[derive(Default)]
pub struct Nonces(Mutex<Seen>);

fn digest(key: &str, nonce: &str) -> [u8; 16] {
    let digest = Sha256::digest(format!("{key}\n{nonce}"));

    std::array::from_fn(|index| digest[index])
}

impl Seen {
    fn accept(&mut self, limits: &Limits, cluster: &str, nonce: [u8; 16], time: u64) -> Result<(), Denied> {
        let held = self.clusters.get(cluster).copied().unwrap_or(0);
        let crowded = self.total >= limits.total && held >= limits.reserve;

        if crowded || held >= limits.share || self.total >= limits.total * 2 {
            return Err(FULL);
        }

        let moment = self.moments.entry(time).or_default();

        if !moment.nonces.insert(nonce) {
            return Err(REPEATED);
        }

        *moment.clusters.entry(cluster.to_string()).or_default() += 1;
        *self.clusters.entry(cluster.to_string()).or_default() += 1;
        self.total += 1;

        Ok(())
    }

    fn forget(&mut self, before: u64) {
        let valid = self.moments.split_off(&before);

        for moment in std::mem::replace(&mut self.moments, valid).into_values() {
            self.total -= moment.nonces.len();

            for (cluster, count) in moment.clusters {
                if let Some(held) = self.clusters.get_mut(&cluster) {
                    *held -= count;
                }
            }
        }

        self.clusters.retain(|_, held| *held > 0);
    }
}

impl Nonces {
    fn lock(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn accept(&self, cluster: &str, key: &str, nonce: &str, time: u64) -> Result<(), Denied> {
        let nonce = digest(key, nonce);

        self.lock().accept(&LIMITS, cluster, nonce, time)
    }

    pub fn forget_expired(&self, now: u64) {
        self.lock().forget(now.saturating_sub(MAX_SKEW_SECS));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nonce_is_remembered_while_its_signature_is_valid() {
        let nonces = Nonces::default();

        nonces.accept("cluster", "key", "a", 1000).unwrap();

        assert_eq!(nonces.accept("cluster", "key", "a", 1000), Err(REPEATED));
        assert!(nonces.accept("cluster", "key", "b", 1000).is_ok());
        assert!(nonces.accept("cluster", "other", "a", 1000).is_ok());

        nonces.forget_expired(1000 + MAX_SKEW_SECS);

        assert_eq!(nonces.accept("cluster", "key", "a", 1000), Err(REPEATED));

        nonces.forget_expired(1001 + MAX_SKEW_SECS);

        assert!(nonces.lock().moments.is_empty());
        assert_eq!(nonces.lock().total, 0);
    }

    #[test]
    fn a_busy_cluster_leaves_room_for_the_others() {
        let limits = Limits {
            total: 10,
            share: 8,
            reserve: 2,
        };
        let mut seen = Seen::default();
        let mut taken = |cluster: &str, first: u8, time| {
            (first..first + 20).filter(|nonce| seen.accept(&limits, cluster, [*nonce; 16], time).is_ok()).count()
        };

        assert_eq!(taken("busy", 0, 1000), 8);
        assert_eq!(taken("second", 20, 1001), 2);
        assert_eq!(taken("third", 40, 1001), 2);

        seen.forget(1001);

        assert_eq!((seen.total, seen.clusters.len()), (4, 2));
        assert!(seen.accept(&limits, "busy", [0; 16], 1002).is_ok());
    }
}
