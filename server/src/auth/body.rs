use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::http::request::Parts;
use axum::http::Method;
use http_body_util::BodyExt;
use synapse_core::limits::{Limits, MIB};
use tokio::sync::Semaphore;

const JSON_BYTES: u64 = MIB;
const WORKFLOW_BYTES: u64 = 8 * MIB;
pub(super) const REGISTER_BYTES: u64 = 16 << 10;
pub(super) const READ_TIMEOUT: Duration = Duration::from_secs(900);
pub(super) const READ_START: Duration = Duration::from_secs(30);
const READ_BYTES_PER_SEC: u64 = 32 << 10;
const DISCARD_TIMEOUT: Duration = Duration::from_secs(30);
const BRIEF_BYTES: u64 = MIB;
const BRIEF_TIMEOUT: Duration = Duration::from_secs(2);

/// The refused bodies that are read at the same time. The rest are answered at once.
static DISCARDS: Semaphore = Semaphore::const_new(64);
static BRIEF_DISCARDS: Semaphore = Semaphore::const_new(64);

pub(super) fn body_limit(limits: &Limits, parts: &Parts) -> u64 {
    match (&parts.method, parts.uri.path()) {
        (&Method::GET, _) => 0,
        (&Method::PUT, _) => limits.upload_bytes,
        (_, "/v1/agents/register" | "/v1/cluster" | "/v1/password" | "/v1/sessions/share") => REGISTER_BYTES,
        (_, "/v1/workflows" | "/v1/jobs") => WORKFLOW_BYTES,
        _ => JSON_BYTES,
    }
}

/// Reads a refused body without keeping it, so the client gets the answer and not a closed connection.
pub(super) async fn discard(body: Body, left: u64) {
    drain(&DISCARDS, body, left, DISCARD_TIMEOUT).await;
}

/// Reads only a small body, for a caller that sends too much.
pub(super) async fn discard_brief(body: Body) {
    drain(&BRIEF_DISCARDS, body, BRIEF_BYTES, BRIEF_TIMEOUT).await;
}

async fn drain(places: &Semaphore, mut body: Body, mut left: u64, patience: Duration) {
    let Ok(_place) = places.try_acquire() else {
        return;
    };

    let read = async {
        while let Some(Ok(frame)) = body.frame().await {
            left = left.saturating_sub(frame.data_ref().map_or(0, |data| data.len() as u64));

            if left == 0 {
                break;
            }
        }
    };

    let _ = tokio::time::timeout(patience, read).await;
}

/// A body must keep arriving: a slow client gives its room back long before the longest upload ends.
pub fn read_timeout(size: u64) -> Duration {
    (READ_START + Duration::from_secs(size / READ_BYTES_PER_SEC)).min(READ_TIMEOUT)
}

/// Joins the body in one buffer, so that many small pieces take no more memory than their bytes.
pub(super) async fn receive(mut body: Body, size: u64) -> Option<Bytes> {
    let declared = body.size_hint().exact().unwrap_or_default();
    let mut received = Vec::with_capacity(declared.min(size) as usize);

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
