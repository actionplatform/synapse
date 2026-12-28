use axum::body::Bytes;
use axum::http::StatusCode;
use sha2::{Digest, Sha256};
use synapse_core::limits::Denied;

const INLINE_DIGEST: usize = 64 << 10;

/// Runs work whose time grows with a body. A large one goes away from the threads that serve requests.
pub async fn digesting<T: Send + 'static>(body: &Bytes, work: impl FnOnce() -> T + Send + 'static) -> Result<T, Denied> {
    if body.len() <= INLINE_DIGEST {
        return Ok(work());
    }

    tokio::task::spawn_blocking(work).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "the upload could not be read"))
}

pub async fn digest(body: &Bytes) -> Result<String, Denied> {
    let bytes = body.clone();

    digesting(body, move || hex::encode(Sha256::digest(&bytes))).await
}
