use std::io::Read;

use axum::body::Bytes;
use axum::http::request::Parts;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use flate2::read::GzDecoder;
use synapse_core::limits::Denied;

const GZIP: &str = "gzip";
const BROKEN: Denied = (StatusCode::BAD_REQUEST, "the body is not valid gzip");
const TOO_LARGE: Denied = (StatusCode::PAYLOAD_TOO_LARGE, "the request body is too large");

pub fn compressed(parts: &Parts) -> bool {
    parts.headers.get(header::CONTENT_ENCODING).is_some_and(|value| value.as_bytes() == GZIP.as_bytes())
}

/// Never holds more than `limit` bytes, whatever the body says it expands to.
pub fn inflate(body: &[u8], limit: u64) -> Result<Bytes, Denied> {
    let mut plain = Vec::new();

    GzDecoder::new(body).take(limit.saturating_add(1)).read_to_end(&mut plain).map_err(|_| BROKEN)?;

    if plain.len() as u64 > limit {
        return Err(TOO_LARGE);
    }

    Ok(plain.into())
}

/// Tells the client that it may compress the bodies it sends.
pub fn advertise(mut response: Response) -> Response {
    response.headers_mut().insert(header::ACCEPT_ENCODING, HeaderValue::from_static(GZIP));

    response
}
