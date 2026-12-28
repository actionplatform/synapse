use std::collections::HashMap;
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use http::StatusCode;

use crate::limits::{Denied, Limits};

/// How many times the allowance of an address a peer gets.
const PEER_SHARE: u32 = 10;

const TOO_FAST: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many requests, try again");

struct Bucket {
    left: f64,
    at: Instant,
}

struct Buckets<K> {
    per_minute: f64,
    held: Mutex<HashMap<K, Bucket>>,
}

impl<K: Eq + Hash + Clone> Buckets<K> {
    fn new(per_minute: u32) -> Self {
        Self {
            per_minute: per_minute.into(),
            held: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<K, Bucket>> {
        self.held.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn level(&self, bucket: &Bucket, now: Instant) -> f64 {
        let refill = now.saturating_duration_since(bucket.at).as_secs_f64() * self.per_minute / 60.0;

        (bucket.left + refill).min(self.per_minute)
    }

    fn empty(&self, key: &K, now: Instant) -> bool {
        self.per_minute > 0.0 && self.lock().get(key).is_some_and(|bucket| self.level(bucket, now) < 1.0)
    }

    /// A node may go on for one more allowance after the others are refused, so that its running tasks survive.
    fn take(&self, key: &K, node: bool, now: Instant) -> bool {
        if self.per_minute == 0.0 {
            return true;
        }

        let floor = if node { -self.per_minute } else { 0.0 };
        let mut held = self.lock();

        let bucket = held.entry(key.clone()).or_insert(Bucket {
            left: self.per_minute,
            at: now,
        });

        bucket.left = self.level(bucket, now);
        bucket.at = now;

        if bucket.left - 1.0 < floor {
            return false;
        }

        bucket.left -= 1.0;

        true
    }

    fn forget_full(&self, now: Instant) {
        self.lock().retain(|_, bucket| self.level(bucket, now) < self.per_minute);
    }
}

pub struct Rates {
    addresses: Buckets<IpAddr>,
    peers: Buckets<IpAddr>,
    clusters: Buckets<String>,
}

impl Rates {
    pub fn new(limits: &Limits) -> Self {
        Self {
            addresses: Buckets::new(limits.address_requests),
            peers: Buckets::new(limits.address_requests.saturating_mul(PEER_SHARE)),
            clusters: Buckets::new(limits.cluster_requests),
        }
    }

    /// Counts a request for the address of its client or, when that is not known, for the peer that brought it.
    pub fn address(&self, address: Option<IpAddr>, peer: IpAddr, node: bool) -> Result<(), Denied> {
        let now = Instant::now();

        let allowed = match address {
            Some(address) => self.addresses.take(&address, node, now),
            None => self.peers.take(&peer, node, now),
        };

        allowed.then_some(()).ok_or(TOO_FAST)
    }

    /// Whether the next request of an address will be refused. It does not count.
    pub fn spent(&self, address: Option<IpAddr>, peer: IpAddr) -> bool {
        let now = Instant::now();

        match address {
            Some(address) => self.addresses.empty(&address, now),
            None => self.peers.empty(&peer, now),
        }
    }

    pub fn cluster(&self, cluster: &String, node: bool) -> Result<(), Denied> {
        self.clusters.take(cluster, node, Instant::now()).then_some(()).ok_or(TOO_FAST)
    }

    pub fn forget_full(&self) {
        let now = Instant::now();

        self.addresses.forget_full(now);
        self.peers.forget_full(now);
        self.clusters.forget_full(now);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn taken(buckets: &Buckets<u8>, key: u8, node: bool, now: Instant) -> usize {
        (0..1000).filter(|_| buckets.take(&key, node, now)).count()
    }

    #[test]
    fn each_key_has_its_own_allowance_and_gets_it_back() {
        let buckets = Buckets::new(60);
        let now = Instant::now();

        assert_eq!(taken(&buckets, 1, false, now), 60);
        assert_eq!(taken(&buckets, 2, false, now), 60);
        assert_eq!(taken(&buckets, 1, false, now + Duration::from_secs(10)), 10);
        assert_eq!(taken(&buckets, 1, false, now + Duration::from_secs(1000)), 60);
    }

    #[test]
    fn a_node_goes_on_after_the_others_are_refused() {
        let buckets = Buckets::new(60);
        let now = Instant::now();

        assert_eq!(taken(&buckets, 1, false, now), 60);
        assert_eq!(taken(&buckets, 1, true, now), 60);
        assert_eq!(taken(&buckets, 1, false, now + Duration::from_secs(30)), 0);
        assert_eq!(taken(&buckets, 1, true, now + Duration::from_secs(30)), 30);
    }

    #[test]
    fn zero_turns_the_limit_off() {
        assert_eq!(taken(&Buckets::new(0), 1, false, Instant::now()), 1000);
    }

    #[test]
    fn a_client_without_a_known_address_counts_for_its_peer() {
        let rates = Rates::new(&Limits {
            address_requests: 2,
            ..Limits::default()
        });
        let known = Some(IpAddr::from([8, 8, 8, 8]));
        let count = |address, peer: [u8; 4]| (0..100).filter(|_| rates.address(address, peer.into(), false).is_ok()).count();

        assert!(!rates.spent(known, [10, 0, 0, 1].into()));
        assert_eq!(count(known, [10, 0, 0, 1]), 2);
        assert!(rates.spent(known, [10, 0, 0, 1].into()) && !rates.spent(None, [10, 0, 0, 1].into()));
        assert_eq!(count(None, [10, 0, 0, 1]), 20);
        assert_eq!(count(None, [10, 0, 0, 2]), 20);
    }

    #[test]
    fn a_full_allowance_is_forgotten() {
        let buckets = Buckets::new(60);
        let now = Instant::now();

        buckets.take(&1, false, now);
        buckets.forget_full(now);

        assert_eq!(buckets.lock().len(), 1);

        buckets.forget_full(now + Duration::from_secs(2));

        assert!(buckets.lock().is_empty());
    }
}
