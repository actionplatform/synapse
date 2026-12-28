mod client;
mod logs;
mod work;

pub mod wire {
    tonic::include_proto!("synapse.v1");
}

use bytes::Bytes;
use sha2::{Digest, Sha256};
use synapse_protocol::identity::{self, Identity};

pub use client::{Late, Link};
pub use work::Watch;

/// The path of every call, before the name of the method.
pub const SERVICE_PATH: &str = "/synapse.v1.Agent/";
/// The status code that the HTTP API would answer.
pub const STATUS_HEADER: &str = "synapse-status";
pub const PART_BYTES: usize = 256 << 10;
pub const MAX_FRAME_BYTES: usize = 2 << 20;

/// What the signature of a frame covers: its place in one call, which the nonce names, and its content.
fn message(nonce: &str, number: u64, payload: &[u8]) -> String {
    format!("synapse frame v1\n{nonce}\n{number}\n{}", hex::encode(Sha256::digest(payload)))
}

/// Signs the frames of one call, in order.
pub struct Signer {
    identity: Identity,
    nonce: String,
    number: u64,
}

impl Signer {
    pub fn new(identity: Identity, nonce: String) -> Self {
        Self {
            identity,
            nonce,
            number: 0,
        }
    }

    pub fn sign(&mut self, content: &impl prost::Message) -> wire::Frame {
        let payload = Bytes::from(content.encode_to_vec());
        let signature = self.identity.sign(&message(&self.nonce, self.number, &payload));

        self.number += 1;

        wire::Frame { payload, signature }
    }
}

/// Checks the frames of one call, in order.
pub struct Checker {
    key: String,
    nonce: String,
    number: u64,
}

impl Checker {
    pub fn new(key: String, nonce: String) -> Self {
        Self {
            key,
            nonce,
            number: 0,
        }
    }

    /// The content of the next frame, or nothing when it was changed, repeated or moved.
    pub fn open<T: prost::Message + Default>(&mut self, frame: wire::Frame) -> Option<T> {
        let message = message(&self.nonce, self.number, &frame.payload);

        self.number += 1;

        identity::verify(&self.key, &frame.signature, identity::now(), &message).then(|| T::decode(frame.payload).ok())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(data: &'static [u8]) -> wire::Part {
        wire::Part {
            data: Bytes::from_static(data),
        }
    }

    #[test]
    fn a_frame_counts_once_in_its_place_and_its_call() {
        let path = std::env::temp_dir().join(format!("synapse-link-{}", std::process::id()));
        let identity = Identity::load_or_create(&path).unwrap();

        std::fs::remove_file(path).unwrap();

        let key = identity.public_key();
        let mut signer = Signer::new(identity, "one".into());
        let first = signer.sign(&part(b"first"));
        let second = signer.sign(&part(b"second"));
        let checker = |nonce: &str| Checker::new(key.clone(), nonce.into());

        let mut good = checker("one");

        assert_eq!(good.open(first.clone()), Some(part(b"first")));
        assert_eq!(good.open::<wire::Part>(first.clone()), None);
        assert_eq!(checker("one").open::<wire::Part>(second.clone()), None);
        assert_eq!(checker("two").open::<wire::Part>(first.clone()), None);

        let changed = wire::Frame {
            payload: second.payload,
            signature: first.signature,
        };

        assert_eq!(checker("one").open::<wire::Part>(changed), None);
    }
}
