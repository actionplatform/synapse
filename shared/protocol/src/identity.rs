use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

pub const KEY_HEADER: &str = "x-synapse-key";
pub const TIME_HEADER: &str = "x-synapse-time";
pub const SIGNATURE_HEADER: &str = "x-synapse-signature";
pub const NONCE_HEADER: &str = "x-synapse-nonce";
pub const JOIN_HEADER: &str = "x-synapse-join";
pub const MAX_SKEW_SECS: u64 = 300;
/// 2027-01-27T00:00:00Z. From then on a request without a nonce is refused.
pub const OLD_SIGNATURE_UNTIL: u64 = 1_801_008_000;

/// What the signature of a request covers.
pub struct Request<'a> {
    pub host: &'a str,
    pub cluster: &'a str,
    pub method: &'a str,
    pub target: &'a str,
    pub time: u64,
    pub nonce: &'a str,
    /// What `digest` returns for the body.
    pub digest: &'a str,
}

#[derive(Clone)]
pub struct Identity {
    key: SigningKey,
    public: String,
}

impl Identity {
    fn new(key: SigningKey) -> Self {
        Self {
            public: hex::encode(key.verifying_key().to_bytes()),
            key,
        }
    }

    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.is_file() {
            let bytes = hex::decode(fs::read_to_string(path)?.trim())?;
            let seed: [u8; 32] = bytes.try_into().map_err(|_| anyhow!("bad key file {}", path.display()))?;

            return Ok(Self::new(SigningKey::from_bytes(&seed)));
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let key = SigningKey::generate(&mut OsRng);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);

        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

        options.open(path)?.write_all(hex::encode(key.to_bytes()).as_bytes())?;

        Ok(Self::new(key))
    }

    pub fn public_key(&self) -> String {
        self.public.clone()
    }

    pub fn sign(&self, message: &str) -> String {
        hex::encode(self.key.sign(message.as_bytes()).to_bytes())
    }
}

pub fn digest(body: &[u8]) -> String {
    hex::encode(Sha256::digest(body))
}

pub fn message(request: &Request) -> String {
    let Request {
        host,
        cluster,
        method,
        target,
        time,
        nonce,
        digest,
    } = request;

    format!("synapse request v2\n{host}\n{cluster}\n{method}\n{target}\n{time}\n{nonce}\n{digest}")
}

/// Names a machine for one cluster, so the identifier of the machine is not sent and two clusters cannot compare theirs.
pub fn device(cluster: &str, machine: &str) -> String {
    hex::encode(Sha256::digest(format!("synapse device v1\n{cluster}\n{machine}")))
}

pub fn valid_device(device: &str) -> bool {
    device.len() == 64 && device.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn create_nonce() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);

    hex::encode(bytes)
}

pub fn valid_nonce(nonce: &str) -> bool {
    nonce.len() == 32 && nonce.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The message of the first version, which covers neither the host nor the cluster.
pub fn old_message(method: &str, target: &str, time: u64, digest: &str) -> String {
    format!("{method}\n{target}\n{time}\n{digest}")
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

pub fn verify(public_key: &str, signature: &str, time: u64, message: &str) -> bool {
    if now().abs_diff(time) > MAX_SKEW_SECS {
        return false;
    }

    let Some(key) = hex::decode(public_key)
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
    else {
        return false;
    };

    let Some(signature) = hex::decode(signature).ok().and_then(|bytes| Signature::from_slice(&bytes).ok()) else {
        return false;
    };

    key.verify(message.as_bytes(), &signature).is_ok()
}

pub fn safe_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_covers_every_part() {
        let path = std::env::temp_dir().join(format!("synapse-key-{}", std::process::id()));
        let identity = Identity::load_or_create(&path).unwrap();
        let time = now();
        let key = identity.public_key();

        let signed = |host, cluster, method, target, nonce, body| {
            message(&Request {
                host,
                cluster,
                method,
                target,
                time,
                nonce,
                digest: &digest(body),
            })
        };

        let original = signed("h", "c", "POST", "/a", "1", b"x");
        let signature = identity.sign(&original);

        assert!(verify(&key, &signature, time, &original));
        assert!(!verify(&key, &signature, time - MAX_SKEW_SECS - 1, &original));

        for other in [
            signed("i", "c", "POST", "/a", "1", b"x"),
            signed("h", "d", "POST", "/a", "1", b"x"),
            signed("h", "c", "PUT", "/a", "1", b"x"),
            signed("h", "c", "POST", "/b", "1", b"x"),
            signed("h", "c", "POST", "/a", "2", b"x"),
            signed("h", "c", "POST", "/a", "1", b"y"),
            old_message("POST", "/a", time, &digest(b"x")),
        ] {
            assert!(!verify(&key, &signature, time, &other), "{other}");
        }

        assert_eq!(Identity::load_or_create(&path).unwrap().public_key(), key);

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_names_that_leave_the_directory() {
        for name in ["", ".", "..", "../x", "a/b", "a\\b", "C:x"] {
            assert!(!safe_name(name), "{name}");
        }

        assert!(safe_name("img-001.png"));
    }
}
