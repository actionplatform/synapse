use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::uri::{Authority, Scheme, Uri};
use axum::http::{header, HeaderName, Method, Request, StatusCode, Version};
use axum::response::Response;
use hyper::client::conn::http2::{Builder, SendRequest};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use synapse_core::limits::Denied;
use synapse_link::SERVICE_PATH;
use synapse_protocol::identity::KEY_HEADER;
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::auth::MOVED;
use crate::connections::Answer;

const CONNECT: Duration = Duration::from_secs(3);
const PING: Duration = Duration::from_secs(10);
/// The requests of one connection. A server lets fewer than 200 of them be open.
const SHARED: usize = 64;
/// Slow readers of all the requests of a connection never fill it: each one holds back this much at most.
const STREAM_WINDOW: u32 = 256 << 10;
const CONNECTION_WINDOW: u32 = STREAM_WINDOW * SHARED as u32;
/// A larger body gets a connection of its own, so that it holds back nobody while it waits to be read.
const SMALL_BODY: u64 = 64 << 10;

/// Not a status that makes a client send the request again, because the other server may have done the work. A node may: what
/// it reports counts once.
const BROKEN: Denied = (StatusCode::BAD_GATEWAY, "the server of this cluster did not answer");

const NO_TARGET: Denied = (StatusCode::BAD_REQUEST, "the address of the request is not valid");

/// What belongs to one connection and does not go on to the next one.
static OWN: [HeaderName; 6] = [
    header::CONNECTION,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
    header::PROXY_AUTHORIZATION,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
];

/// A connection to another server, for as long as somebody uses it.
#[derive(Clone)]
pub struct Road {
    send: SendRequest<Body>,
    /// Counts those who use the connection.
    users: Arc<()>,
}

/// The connections to the other servers, by address.
#[derive(Default)]
pub struct Hops(Mutex<HashMap<String, Vec<Road>>>);

async fn connect(address: &str) -> io::Result<Road> {
    let opening = async {
        let stream = TcpStream::connect(address).await?;

        stream.set_nodelay(true)?;

        Builder::new(TokioExecutor::new())
            .timer(TokioTimer::new())
            .keep_alive_interval(PING)
            .keep_alive_timeout(PING)
            .keep_alive_while_idle(true)
            .initial_stream_window_size(STREAM_WINDOW)
            .initial_connection_window_size(CONNECTION_WINDOW)
            .handshake(TokioIo::new(stream))
            .await
            .map_err(io::Error::other)
    };

    let (send, connection) = timeout(CONNECT, opening).await??;

    tokio::spawn(async move {
        let _ = connection.await;
    });

    Ok(Road {
        send,
        users: Arc::default(),
    })
}

fn large(parts: &Parts) -> bool {
    let size: Option<u64> = parts.headers.get(header::CONTENT_LENGTH).and_then(|size| size.to_str().ok()?.parse().ok());
    let path = parts.uri.path();

    match size {
        Some(size) => size > SMALL_BODY,
        None if parts.headers.contains_key(header::TRANSFER_ENCODING) || parts.method == Method::PUT => true,
        None => path.strip_prefix(SERVICE_PATH) == Some("Write"),
    }
}

impl Hops {
    /// A connection that can take the request. Nothing of the request was sent when it fails.
    pub async fn reach(&self, address: &str, parts: &Parts) -> io::Result<Road> {
        if large(parts) {
            return connect(address).await;
        }

        let known = {
            let mut roads = self.0.lock().unwrap_or_else(PoisonError::into_inner);

            roads.retain(|_, roads| {
                roads.retain(|road| !road.send.is_closed());

                !roads.is_empty()
            });

            roads.get(address).and_then(|roads| roads.iter().find(|road| Arc::strong_count(&road.users) <= SHARED).cloned())
        };

        if let Some(mut road) = known {
            if road.send.ready().await.is_ok() {
                return Ok(road);
            }
        }

        let road = connect(address).await?;

        self.0.lock().unwrap_or_else(PoisonError::into_inner).entry(address.to_string()).or_default().push(road.clone());

        Ok(road)
    }
}

/// The same target, with the name that the caller asked for.
fn target(parts: &Parts, address: &str) -> Option<Uri> {
    let named = parts.uri.authority().cloned();
    let asked = || parts.headers.get(header::HOST).and_then(|host| Authority::try_from(host.as_bytes()).ok());
    let authority = named.or_else(asked).or_else(|| address.parse().ok())?;

    let mut target = parts.uri.clone().into_parts();

    target.scheme = Some(Scheme::HTTP);
    target.authority = Some(authority);
    target.path_and_query = target.path_and_query.or_else(|| "/".parse().ok());

    Uri::from_parts(target).ok()
}

/// Why another server did not answer.
pub enum Failure {
    /// Nothing was sent, so the request may go again.
    Unsent(Box<Request<Body>>),
    Broken(Denied),
}

impl Road {
    pub async fn send(mut self, address: &str, mut parts: Parts, body: Body) -> Result<Response, Failure> {
        parts.uri = target(&parts, address).ok_or(Failure::Broken(NO_TARGET))?;
        parts.version = Version::HTTP_2;

        for name in &OWN {
            parts.headers.remove(name);
        }

        if parts.headers.get(header::TE).is_some_and(|value| value != "trailers") {
            parts.headers.remove(header::TE);
        }

        let broken = if parts.headers.contains_key(KEY_HEADER) { MOVED } else { BROKEN };

        let answer = self.send.try_send_request(Request::from_parts(parts, body)).await.map_err(|mut error| {
            if let Some(request) = error.take_message() {
                return Failure::Unsent(Box::new(request));
            }

            tracing::warn!("another server did not answer: {}", error.into_error());

            Failure::Broken(broken)
        })?;

        let mut answer = answer.map(|body| {
            Body::new(Answer {
                body: Body::new(body),
                _kept: self.users,
            })
        });

        *answer.version_mut() = Version::default();

        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(request: axum::http::request::Builder) -> Parts {
        request.body(()).unwrap().into_parts().0
    }

    #[test]
    fn the_next_server_sees_the_name_that_the_caller_asked_for() {
        let told = |parts: &Parts| target(parts, "10.0.0.2:7878").unwrap().to_string();
        let old = parts(Request::get("/v1/nodes?a=1").header("host", "synapse.example.com"));
        let new = parts(Request::get("https://synapse.example.com/v1/nodes"));

        assert_eq!(told(&old), "http://synapse.example.com/v1/nodes?a=1");
        assert_eq!(told(&new), "http://synapse.example.com/v1/nodes");
        assert_eq!(told(&parts(Request::get("/"))), "http://10.0.0.2:7878/");
    }

    #[test]
    fn a_large_body_travels_alone() {
        let post = |name: &str, value: &str| parts(Request::post("/v1/tasks").header(name, value));

        assert!(large(&post("content-length", "70000")) && large(&post("transfer-encoding", "chunked")));
        assert!(!large(&post("content-length", "700")) && !large(&parts(Request::get("/v1/tasks"))));
        assert!(large(&parts(Request::post("/synapse.v1.Agent/Write"))));
        assert!(!large(&parts(Request::post("/synapse.v1.Agent/Work"))));
    }
}
