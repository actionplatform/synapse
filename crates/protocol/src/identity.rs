use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::OsRng;
use sha2::{Digest, Sha256};

pub const KEY_HEADER: &str = "x-synapse-key";
pub const TIME_HEADER: &str = "x-synapse-time";
pub const SIGNATURE_HEADER: &str = "x-synapse-signature";
pub const JOIN_HEADER: &str = "x-synapse-join";
pub const MAX_SKEW_SECS: u64 = 300;

#[derive(Clone)]
pub struct Identity {
    key: SigningKey,
}

impl Identity {
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.is_file() {
            let bytes = hex::decode(fs::read_to_string(path)?.trim())?;
            let seed: [u8; 32] = bytes.try_into().map_err(|_| anyhow!("bad key file {}", path.display()))?;

            return Ok(Self { key: SigningKey::from_bytes(&seed) });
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

        Ok(Self { key })
    }

    pub fn public_key(&self) -> String {
        hex::encode(self.key.verifying_key().to_bytes())
    }

    pub fn sign(&self, method: &str, target: &str, time: u64, body: &[u8]) -> String {
        hex::encode(self.key.sign(message(method, target, time, body).as_bytes()).to_bytes())
    }
}

fn message(method: &str, target: &str, time: u64, body: &[u8]) -> String {
    format!("{method}\n{target}\n{time}\n{}", hex::encode(Sha256::digest(body)))
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

pub fn verify(public_key: &str, signature: &str, method: &str, target: &str, time: u64, body: &[u8]) -> bool {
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

    let Some(signature) = hex::decode(signature)
        .ok()
        .and_then(|bytes| Signature::from_slice(&bytes).ok())
    else {
        return false;
    };

    key.verify(message(method, target, time, body).as_bytes(), &signature).is_ok()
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
        let signature = identity.sign("POST", "/a", time, b"x");
        let key = identity.public_key();

        assert!(verify(&key, &signature, "POST", "/a", time, b"x"));
        assert!(!verify(&key, &signature, "POST", "/b", time, b"x"));
        assert!(!verify(&key, &signature, "POST", "/a", time, b"y"));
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
