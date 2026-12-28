use http::StatusCode;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::limits::{refused, Denied, Refused, MAX_NAME};

/// A digest of the application and the key of a request.
pub(crate) type Sent = [u8; 32];

const BAD_KEY: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "a request key has 1 to 255 bytes");
pub(crate) const OTHER: Denied = (StatusCode::CONFLICT, "this request key was used for something else");

/// Whether the request is the one that was kept, when both have the same key.
pub(crate) fn same<T: Serialize>(sent: &T, kept: &T) -> Result<(), Refused> {
    if serde_json::to_vec(sent).ok() == serde_json::to_vec(kept).ok() {
        return Ok(());
    }

    Err(refused(OTHER))
}

pub(crate) fn sent(application: &Option<String>, key: &Option<String>) -> Option<Sent> {
    let key = key.as_ref()?;

    Some(Sha256::digest(serde_json::to_vec(&(application, key)).ok()?).into())
}

/// Checks the key that makes a repeated request answer what the first one did.
pub(crate) fn key(text: Option<&str>) -> Result<Option<&str>, Refused> {
    match text {
        Some(key) if key.is_empty() || key.len() > MAX_NAME || key.contains('\0') => Err(refused(BAD_KEY)),
        key => Ok(key),
    }
}
