use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

pub const CLUSTER_HEADER: &str = "x-synapse-cluster";
pub const LOCAL_HEADER: &str = "x-synapse-local";
pub const MIN_PASSWORD: usize = 12;
pub const MAX_PASSWORD: usize = 256;
pub const ADMIN_PREFIX: &str = "syn_admin_";
pub const JOIN_PREFIX: &str = "syn_join_";
pub const SESSION_PREFIX: &str = "syn_session_";
/// A session that the owner gave to an application.
pub const APPLICATION_PREFIX: &str = "syn_session_app_";
/// The key of an application, with limits of its own.
pub const KEY_PREFIX: &str = "syn_key_";
pub const MIN_TOKEN: usize = 32;
pub const MAX_TOKEN: usize = 256;

const MIN_DISTINCT: usize = 10;
const MAX_EMAIL: usize = 254;
const MAX_LOCAL: usize = 64;

pub fn random() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);

    hex::encode(bytes)
}

pub fn create_token() -> String {
    format!("{ADMIN_PREFIX}{}", random())
}

pub fn create_session() -> String {
    format!("{SESSION_PREFIX}{}", random())
}

pub fn create_application_session() -> String {
    format!("{APPLICATION_PREFIX}{}", random())
}

pub fn create_key() -> String {
    format!("{KEY_PREFIX}{}", random())
}

pub fn valid_admin(token: &str) -> bool {
    let mut distinct: Vec<u8> = token.bytes().collect();
    distinct.sort_unstable();
    distinct.dedup();

    (MIN_TOKEN..=MAX_TOKEN).contains(&token.len())
        && token.bytes().all(|byte| byte.is_ascii_graphic())
        && distinct.len() >= MIN_DISTINCT
        && !token.starts_with(JOIN_PREFIX)
        && !token.starts_with(SESSION_PREFIX)
        && !token.starts_with(KEY_PREFIX)
}

pub fn valid_join(token: &str) -> bool {
    token.strip_prefix(JOIN_PREFIX).is_some_and(lower_hex)
}

pub fn valid_session(token: &str) -> bool {
    valid_application_session(token) || token.strip_prefix(SESSION_PREFIX).is_some_and(lower_hex)
}

pub fn valid_application_session(token: &str) -> bool {
    token.strip_prefix(APPLICATION_PREFIX).is_some_and(lower_hex)
}

pub fn valid_key(token: &str) -> bool {
    token.strip_prefix(KEY_PREFIX).is_some_and(lower_hex)
}

pub fn lower_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn join_token(admin: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(admin.as_bytes()).expect("any key length is accepted");
    mac.update(b"synapse join v1");

    format!("{JOIN_PREFIX}{}", hex::encode(mac.finalize().into_bytes()))
}

/// The email of an owner as the server keeps it, or nothing when the text is not an email address.
pub fn email(text: &str) -> Option<String> {
    let email = text.trim().to_lowercase();
    let (local, domain) = email.split_once('@')?;

    let valid = !local.is_empty()
        && local.len() <= MAX_LOCAL
        && email.len() <= MAX_EMAIL
        && !domain.contains('@')
        && domain.contains('.')
        && domain.split('.').all(|part| !part.is_empty())
        && !email.chars().any(|letter| letter.is_whitespace() || letter.is_control());

    valid.then_some(email)
}

pub fn valid_password(password: &str) -> bool {
    password.chars().count() >= MIN_PASSWORD && password.len() <= MAX_PASSWORD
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
        assert!(!valid_admin(&create_session()) && valid_session(&create_session()));
        assert!(!valid_application_session(&create_session()));
        assert!(valid_session(&create_application_session()) && valid_application_session(&create_application_session()));
        assert!(!valid_admin(&create_application_session()));
        assert!(!valid_admin(&create_key()) && !valid_session(&create_key()) && valid_key(&create_key()));
        assert_eq!(join, join_token(&admin));
        assert_ne!(id(&join), id(&join_token(&create_token())));
    }

    #[test]
    fn an_email_is_kept_in_one_form() {
        assert_eq!(email("  Ana.Lima@Example.COM \n").as_deref(), Some("ana.lima@example.com"));

        for text in ["", "ana", "@example.com", "ana@", "ana@example", "ana@example.", "a@b@example.com", "a b@example.com"] {
            assert_eq!(email(text), None, "{text:?}");
        }

        assert_eq!(email(&format!("{}@example.com", "a".repeat(65))), None);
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
