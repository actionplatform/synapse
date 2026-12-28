use std::time::Duration;

use synapse_protocol::identity;

use super::body::*;
use super::signature::*;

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
