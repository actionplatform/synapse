use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::request::Parts;
use axum::http::Method;
use http_body_util::BodyExt;
use synapse_core::limits::{Limits, MIB};

const JSON_BYTES: u64 = MIB;
const WORKFLOW_BYTES: u64 = 8 * MIB;
pub(super) const REGISTER_BYTES: u64 = 16 << 10;
pub(super) const READ_TIMEOUT: Duration = Duration::from_secs(900);
pub(super) const READ_START: Duration = Duration::from_secs(30);
const READ_BYTES_PER_SEC: u64 = 32 << 10;
const DISCARD_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn body_limit(limits: &Limits, parts: &Parts) -> u64 {
    match (&parts.method, parts.uri.path()) {
        (&Method::GET, _) => 0,
        (&Method::PUT, _) => limits.upload_bytes,
        (_, "/v1/agents/register" | "/v1/cluster" | "/v1/password" | "/v1/sessions/share") => REGISTER_BYTES,
        (_, "/v1/workflows") => WORKFLOW_BYTES,
        _ => JSON_BYTES,
    }
}

/// Reads a refused body without keeping it, so the client gets the answer and not a closed connection.
pub(super) async fn discard(mut body: Body, mut left: u64) {
    let read = async {
        while let Some(Ok(frame)) = body.frame().await {
            left = left.saturating_sub(frame.data_ref().map_or(0, |data| data.len() as u64));

            if left == 0 {
                break;
            }
        }
    };

    let _ = tokio::time::timeout(DISCARD_TIMEOUT, read).await;
}

/// A body must keep arriving: a slow client gives its room back long before the longest upload ends.
pub fn read_timeout(size: u64) -> Duration {
    (READ_START + Duration::from_secs(size / READ_BYTES_PER_SEC)).min(READ_TIMEOUT)
}

/// Joins the body in one buffer, so that many small pieces take no more memory than their bytes.
pub(super) async fn receive(mut body: Body, size: u64) -> Option<Bytes> {
    let mut received = Vec::new();

    while let Some(frame) = body.frame().await {
        let Ok(data) = frame.ok()?.into_data() else {
            continue;
        };

        if (received.len() + data.len()) as u64 > size {
            return None;
        }

        received.extend_from_slice(&data);
    }

    received.shrink_to_fit();

    Some(received.into())
}
