use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

pub const CLUSTER_HEADER: &str = "x-synapse-cluster";
pub const ADMIN_PREFIX: &str = "syn_admin_";
pub const JOIN_PREFIX: &str = "syn_join_";
pub const MIN_TOKEN: usize = 32;
pub const MAX_TOKEN: usize = 256;

const MIN_DISTINCT: usize = 10;

pub fn create_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);

    format!("{ADMIN_PREFIX}{}", hex::encode(bytes))
}

pub fn valid_admin(token: &str) -> bool {
    let mut distinct: Vec<u8> = token.bytes().collect();
    distinct.sort_unstable();
    distinct.dedup();

    (MIN_TOKEN..=MAX_TOKEN).contains(&token.len())
        && token.bytes().all(|byte| byte.is_ascii_graphic())
        && distinct.len() >= MIN_DISTINCT
        && !token.starts_with(JOIN_PREFIX)
}

pub fn valid_join(token: &str) -> bool {
    token.strip_prefix(JOIN_PREFIX).is_some_and(lower_hex)
}

pub fn lower_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn join_token(admin: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(admin.as_bytes()).expect("any key length is accepted");
    mac.update(b"synapse join v1");

    format!("{JOIN_PREFIX}{}", hex::encode(mac.finalize().into_bytes()))
}

pub fn id(join: &str) -> String {
    hex::encode(Sha256::digest(format!("synapse cluster v1\n{join}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_token_is_stable_and_is_not_an_admin_token() {
        let admin = create_token();
        let join = join_token(&admin);

        assert!(valid_admin(&admin));
        assert!(valid_join(&join));
        assert!(!valid_admin(&join));
        assert_eq!(join, join_token(&admin));
        assert_ne!(id(&join), id(&join_token(&create_token())));
    }

    #[test]
    fn rejects_weak_tokens() {
        for token in ["", "my-secret", &"a".repeat(64), &format!("{} ", "0123456789abcdef".repeat(2))] {
            assert!(!valid_admin(token), "{token:?}");
        }

        assert!(!valid_join("syn_join_short"));
        assert!(!valid_join(&format!("{JOIN_PREFIX}{}", "A".repeat(64))));
    }
}
