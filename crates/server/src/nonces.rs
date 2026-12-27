use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use axum::http::StatusCode;
use sha2::{Digest, Sha256};
use synapse_protocol::identity::MAX_SKEW_SECS;

use crate::limits::Denied;

const MAX_NONCES: usize = 2_000_000;

const REPEATED: Denied = (StatusCode::UNAUTHORIZED, "this request was already received");
const FULL: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many requests, try again");

/// The nonces of the signatures that are still valid, by the time that was signed with them.
#[derive(Default)]
pub struct Nonces(Mutex<BTreeMap<u64, HashSet<[u8; 16]>>>);

fn digest(key: &str, nonce: &str) -> [u8; 16] {
    let digest = Sha256::digest(format!("{key}\n{nonce}"));

    std::array::from_fn(|index| digest[index])
}

impl Nonces {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<u64, HashSet<[u8; 16]>>> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn accept(&self, key: &str, nonce: &str, time: u64) -> Result<(), Denied> {
        let mut seen = self.lock();

        if seen.values().map(HashSet::len).sum::<usize>() >= MAX_NONCES {
            return Err(FULL);
        }

        let new = seen.entry(time).or_default().insert(digest(key, nonce));

        new.then_some(()).ok_or(REPEATED)
    }

    pub fn forget_expired(&self, now: u64) {
        let mut seen = self.lock();
        let valid = seen.split_off(&now.saturating_sub(MAX_SKEW_SECS));

        *seen = valid;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nonce_is_remembered_while_its_signature_is_valid() {
        let nonces = Nonces::default();

        nonces.accept("key", "a", 1000).unwrap();

        assert_eq!(nonces.accept("key", "a", 1000), Err(REPEATED));
        assert!(nonces.accept("key", "b", 1000).is_ok());
        assert!(nonces.accept("other", "a", 1000).is_ok());

        nonces.forget_expired(1000 + MAX_SKEW_SECS);

        assert_eq!(nonces.accept("key", "a", 1000), Err(REPEATED));

        nonces.forget_expired(1001 + MAX_SKEW_SECS);

        assert!(nonces.lock().is_empty());
    }
}
