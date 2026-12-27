use std::fs;
use std::net::IpAddr;
use std::time::Duration;

use synapse_protocol::identity;

use super::body::*;
use super::nodes::*;
use super::registry::*;
use super::sessions::*;
use super::signature::*;

fn owner(email: &str) -> Owner {
    Owner {
        email: email.into(),
        password: "hash".into(),
        join_token: "join".into(),
    }
}

#[tokio::test]
async fn registry_keeps_revocations_per_cluster_across_restarts() {
    let path = std::env::temp_dir().join(format!("synapse-nodes-{}.json", std::process::id()));
    let key = "ab".repeat(32);

    let registry = Registry::load(Some(path.clone())).unwrap();
    registry.admit("one", &key, true, None).await.unwrap();
    registry.admit("two", &key, true, None).await.unwrap();
    registry.revoke("one", "abab").await.unwrap();

    let registry = Registry::load(Some(path.clone())).unwrap();

    assert!(registry.admit("one", &key, true, None).await.is_err());
    assert!(registry.admit("two", &key, false, None).await.is_ok());
    assert!(registry.admit("three", &key, false, None).await.is_err());

    fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn a_drained_node_stays_drained_across_restarts() {
    let path = std::env::temp_dir().join(format!("synapse-drained-{}.json", std::process::id()));
    let registry = Registry::load(Some(path.clone())).unwrap();

    registry.admit("one", "abc", true, None).await.unwrap();
    registry.rule("one", "ab", |rules| rules.drained = true).await.unwrap();

    let registry = Registry::load(Some(path.clone())).unwrap();

    assert!(registry.rules("one", "abc").drained);
    assert!(registry.admit("one", "abc", false, None).await.is_ok());

    registry.rule("one", "ab", |rules| rules.drained = false).await.unwrap();

    assert!(!registry.rules("one", "abc").drained);
    assert!(registry.rule("two", "ab", |rules| rules.drained = true).await.is_err());

    fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn registry_ignores_the_format_without_clusters() {
    let path = std::env::temp_dir().join(format!("synapse-old-nodes-{}.json", std::process::id()));
    fs::write(&path, r#"{"abc":{"revoked":false}}"#).unwrap();

    let registry = Registry::load(Some(path.clone())).unwrap();

    assert!(registry.admit("one", "abc", false, None).await.is_err());

    fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn one_address_cannot_fill_the_registry() {
    let registry = Registry::load(None).unwrap();
    let registry = &registry;
    let join = |number: usize, last| async move {
        registry.admit(&format!("cluster-{number}"), "key", true, Some(IpAddr::from([1, 1, 1, last]))).await
    };

    for number in 0..ADDRESS_KEYS {
        join(number, 1).await.unwrap();
    }

    assert!(join(ADDRESS_KEYS, 1).await.is_err());
    assert!(join(0, 1).await.is_ok());
    assert!(join(ADDRESS_KEYS, 2).await.is_ok());
}

#[tokio::test]
async fn a_registry_without_owners_keeps_its_clusters() {
    let path = std::env::temp_dir().join(format!("synapse-owners-{}.json", std::process::id()));
    fs::write(&path, r#"{"clusters":{"one":{"abc":{"revoked":false,"seen":1}}}}"#).unwrap();

    let registry = Registry::load(Some(path.clone())).unwrap();

    assert!(registry.exists("one") && !registry.exists("two"));
    assert!(registry.owner("one").is_none());

    registry.create("one", owner("ana@example.com"), None).await.unwrap();

    let session = registry.open_session("one", "hash").await.unwrap();
    let registry = Registry::load(Some(path.clone())).unwrap();

    assert_eq!(registry.owner("one").unwrap().email, "ana@example.com");
    assert_eq!(registry.session(&session).unwrap().0, "one");
    assert!(registry.create("two", owner("ana@example.com"), None).await.is_err());
    assert!(registry.create("one", owner("bia@example.com"), None).await.is_err());

    let saved = fs::read_to_string(&path).unwrap();

    assert!(!saved.contains(&session));

    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);

    fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn a_new_password_ends_sessions_and_recoveries() {
    let registry = Registry::load(None).unwrap();

    registry.create("one", owner("ana@example.com"), None).await.unwrap();

    let session = registry.open_session("one", "hash").await.unwrap();
    let recovery = registry.open_recovery("one", identity::now());

    registry.set_password("one", "other".into()).await.unwrap();

    assert!(registry.session(&session).is_none());
    assert_eq!(registry.take_recovery(&recovery, identity::now()), None);
    assert!(registry.open_session("one", "hash").await.is_err());
}

#[tokio::test]
async fn a_session_expires() {
    let registry = Registry::load(None).unwrap();

    registry.create("one", owner("ana@example.com"), None).await.unwrap();

    let session = registry.open_session("one", "hash").await.unwrap();

    registry.lock().sessions.values_mut().for_each(|session| session.expires = identity::now());

    assert!(registry.session(&session).is_none());
}

#[test]
fn a_recovery_works_once_and_for_half_an_hour() {
    let registry = Registry::load(None).unwrap();
    let used = registry.open_recovery("one", 1000);

    assert_eq!(registry.take_recovery(&used, 1000 + RECOVERY_SECS - 1).as_deref(), Some("one"));
    assert_eq!(registry.take_recovery(&used, 1000), None);

    let late = registry.open_recovery("one", 1000);

    assert_eq!(registry.take_recovery(&late, 1000 + RECOVERY_SECS), None);

    let replaced = registry.open_recovery("one", 1000);
    let last = registry.open_recovery("one", 1000);

    assert_eq!(registry.take_recovery(&replaced, 1000), None);
    assert!(!registry.recoveries().contains_key(&last));
    assert!(registry.take_recovery(&last, 1000).is_some());
}

#[tokio::test]
async fn one_address_cannot_take_every_cluster() {
    let registry = Registry::load(None).unwrap();
    let registry = &registry;
    let create = |number: usize, last| async move {
        let owner = owner(&format!("{number}@example.com"));

        registry.create(&format!("cluster-{number}"), owner, Some(IpAddr::from([1, 1, 1, last]))).await
    };

    for number in 0..ADDRESS_CLUSTERS {
        create(number, 1).await.unwrap();
    }

    assert!(create(ADDRESS_CLUSTERS, 1).await.is_err());
    assert!(create(ADDRESS_CLUSTERS, 2).await.is_ok());
}

#[test]
fn the_old_signature_has_a_last_day() {
    assert!(old_signature_allowed(identity::OLD_SIGNATURE_UNTIL - 1).is_ok());
    assert_eq!(old_signature_allowed(identity::OLD_SIGNATURE_UNTIL), Err(OLD_NODE));
}

#[test]
fn a_body_has_the_time_its_size_needs() {
    assert_eq!(read_timeout(0), READ_START);
    assert_eq!(read_timeout(1 << 20), READ_START + Duration::from_secs(32));
    assert_eq!(read_timeout(1 << 30), READ_TIMEOUT);
}

#[tokio::test]
async fn a_code_of_a_shared_session_ends_after_a_minute() {
    let registry = Registry::load(None).unwrap();

    registry.create("one", owner("ana@example.com"), None).await.unwrap();

    let secret = digest("secret");
    let late = registry.share_session("one", secret.clone(), 1000);

    assert!(registry.claim_session(&late, "secret", 1000 + SHARE_SECS).await.is_err());

    let code = registry.share_session("one", secret, 1000);

    assert!(registry.claim_session(&code, "secret", 1000 + SHARE_SECS - 1).await.is_ok());
}
