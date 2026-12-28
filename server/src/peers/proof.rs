use std::net::{IpAddr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use synapse_core::limits::Denied;
use synapse_protocol::identity::now;

use crate::account::Local;

const HEADER: &str = "x-synapse-peer";
/// How far apart the clocks of two servers may be.
const SKEW_SECS: u64 = 60;
const NOT_A_PEER: Denied = (StatusCode::BAD_GATEWAY, "not a valid word of another server: compare the clocks of the servers");

/// What a server tells another one about a request that it passes on.
#[derive(Clone, Debug, PartialEq)]
pub struct Hop {
    /// The machine that sent the request to the first server.
    pub peer: SocketAddr,
    /// The servers that passed it on.
    pub count: u32,
    /// Whether the caller showed the key file of the first server.
    pub local: bool,
}

/// Signs what the servers tell each other, with the secret in their database.
pub struct Proofs(String);

impl Proofs {
    pub fn new(secret: String) -> Self {
        Self(secret)
    }

    fn mac(&self, told: &str, parts: &Parts) -> Option<Hmac<Sha256>> {
        let target = parts.uri.path_and_query().map_or("/", |target| target.as_str());
        let mut mac = Hmac::<Sha256>::new_from_slice(self.0.as_bytes()).ok()?;

        mac.update(format!("{told}\n{}\n{target}", parts.method).as_bytes());

        Some(mac)
    }

    /// A part of the state that stands for a text, which nobody else can compute.
    pub fn scatter(&self, text: &str) -> String {
        let mac = Hmac::<Sha256>::new_from_slice(self.0.as_bytes()).map(|mac| mac.chain_update(text.as_bytes()));

        mac.map(|mac| hex::encode(mac.finalize().into_bytes())).unwrap_or_default()
    }

    /// Writes the header of a request that goes to another server.
    pub fn sign(&self, hop: &Hop, parts: &mut Parts) {
        let told = format!("{} {} {} {}", now(), hop.peer, hop.count, hop.local);

        let Some(mac) = self.mac(&told, parts) else {
            return;
        };

        let signed = format!("{told} {}", hex::encode(mac.finalize().into_bytes()));

        if let Ok(value) = HeaderValue::from_str(&signed) {
            parts.headers.insert(HEADER, value);
        }
    }

    fn read(&self, parts: &Parts) -> Option<Hop> {
        let (told, mac) = parts.headers.get(HEADER)?.to_str().ok()?.rsplit_once(' ')?;

        self.mac(told, parts)?.verify_slice(&hex::decode(mac).ok()?).ok()?;

        let mut values = told.split(' ');
        let time: u64 = values.next()?.parse().ok()?;

        let hop = Hop {
            peer: values.next()?.parse().ok()?,
            count: values.next()?.parse().ok()?,
            local: values.next()?.parse().ok()?,
        };

        (now().abs_diff(time) <= SKEW_SECS).then_some(hop)
    }

    /// Reads the header of a request that another server passed on, and takes it out. One that is not valid ends the request:
    /// without it nobody counts the hops.
    pub fn take(&self, parts: &mut Parts) -> Result<Option<Hop>, Denied> {
        if !parts.headers.contains_key(HEADER) {
            return Ok(None);
        }

        let hop = self.read(parts).ok_or(NOT_A_PEER)?;

        parts.headers.remove(HEADER);

        parts.extensions.insert(ConnectInfo(hop.peer));

        if hop.local {
            parts.extensions.insert(Local);
        }

        Ok(Some(hop))
    }
}

/// The machine at the other end of the connection.
pub fn peer(parts: &Parts) -> SocketAddr {
    let nobody = SocketAddr::new(IpAddr::from([0, 0, 0, 0]), 0);

    parts.extensions.get::<ConnectInfo<SocketAddr>>().map_or(nobody, |ConnectInfo(peer)| *peer)
}

#[cfg(test)]
mod tests {
    use axum::http::Request;

    use super::*;

    fn parts(target: &str) -> Parts {
        Request::get(target).body(()).unwrap().into_parts().0
    }

    fn hop() -> Hop {
        Hop {
            peer: "[2600::1]:443".parse().unwrap(),
            count: 2,
            local: true,
        }
    }

    #[test]
    fn a_server_believes_only_those_that_know_the_secret() {
        let proofs = Proofs::new("secret".into());
        let mut told = parts("/v1/tasks?job=1");

        proofs.sign(&hop(), &mut told);

        let header = told.headers[HEADER].clone();

        assert_eq!(proofs.take(&mut told), Ok(Some(hop())));
        assert_eq!(peer(&told), hop().peer);
        assert!(told.extensions.get::<Local>().is_some());
        assert_eq!(proofs.take(&mut told), Ok(None));

        for (target, proofs) in [("/v1/tasks?job=2", &proofs), ("/v1/tasks?job=1", &Proofs::new("other".into()))] {
            let mut forged = parts(target);

            forged.headers.insert(HEADER, header.clone());

            assert_eq!(proofs.take(&mut forged), Err(NOT_A_PEER));
            assert!(forged.extensions.get::<Local>().is_none());
        }
    }

    #[test]
    fn an_old_word_does_not_count() {
        let proofs = Proofs::new("secret".into());
        let mut old = parts("/");
        let told = format!("{} 10.0.0.1:80 1 false", now() - SKEW_SECS - 5);
        let mac = hex::encode(proofs.mac(&told, &old).unwrap().finalize().into_bytes());

        old.headers.insert(HEADER, format!("{told} {mac}").parse().unwrap());

        assert_eq!(proofs.take(&mut old), Err(NOT_A_PEER));
    }
}
