use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::{pin, Pin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Request};
use axum::serve::{Listener, ListenerExt, TapIo};
use axum::Router;
use hyper::body::{Frame, Incoming, SizeHint};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, Semaphore};
use tokio::time::{sleep, timeout, Sleep};
use tower_service::Service;

use crate::told;

const FIRST_REQUEST: Duration = Duration::from_secs(30);
const NEXT_REQUEST: Duration = Duration::from_secs(620);
/// Shorter than the 10 seconds that Docker waits before it kills a container.
pub const LAST_ANSWERS: Duration = Duration::from_secs(5);
const STALLED: Duration = Duration::from_secs(120);
const PING: Duration = Duration::from_secs(60);

/// Sends small answers at once, without waiting for the client to acknowledge the earlier ones.
fn without_delay(listener: TcpListener) -> TapIo<TcpListener, fn(&mut TcpStream)> {
    listener.tap_io(|stream| {
        if let Err(error) = stream.set_nodelay(true) {
            tracing::warn!("could not set TCP_NODELAY: {error}");
        }
    })
}

/// A connection that fails when its client takes none of the answer for too long.
struct Watched {
    stream: TcpStream,
    stalled: Option<Pin<Box<Sleep>>>,
}

impl Watched {
    fn watch(&mut self, context: &mut Context, written: Poll<io::Result<usize>>) -> Poll<io::Result<usize>> {
        if written.is_ready() {
            self.stalled = None;

            return written;
        }

        let stalled = self.stalled.get_or_insert_with(|| Box::pin(sleep(STALLED)));

        stalled.as_mut().poll(context).map(|()| Err(io::ErrorKind::TimedOut.into()))
    }
}

impl AsyncRead for Watched {
    fn poll_read(mut self: Pin<&mut Self>, context: &mut Context, buffer: &mut ReadBuf) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(context, buffer)
    }
}

impl AsyncWrite for Watched {
    fn poll_write(mut self: Pin<&mut Self>, context: &mut Context, bytes: &[u8]) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(context, bytes);

        self.watch(context, written)
    }

    fn poll_write_vectored(mut self: Pin<&mut Self>, context: &mut Context, parts: &[io::IoSlice]) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(context, parts);

        self.watch(context, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(context)
    }
}

/// The requests of one connection.
#[derive(Default)]
struct Requests {
    asked: AtomicUsize,
    open: AtomicUsize,
}

/// A request that is open until its answer was sent.
struct Open(Arc<Requests>);

impl Open {
    fn new(requests: &Arc<Requests>) -> Self {
        requests.asked.fetch_add(1, Ordering::Relaxed);
        requests.open.fetch_add(1, Ordering::Relaxed);

        Self(requests.clone())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::Relaxed);
    }
}

/// An answer that keeps something until it was sent.
pub struct Answer<T> {
    pub body: Body,
    pub _kept: T,
}

impl<T: Unpin> hyper::body::Body for Answer<T> {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.body).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// Waits until a connection has nothing more to do, and answers whether it ever asked for something.
async fn quiet(requests: &Requests) -> bool {
    sleep(FIRST_REQUEST).await;

    let mut asked = requests.asked.load(Ordering::Relaxed);

    if asked == 0 {
        return false;
    }

    loop {
        sleep(NEXT_REQUEST).await;

        let before = std::mem::replace(&mut asked, requests.asked.load(Ordering::Relaxed));

        if asked == before && requests.open.load(Ordering::Relaxed) == 0 {
            return true;
        }
    }
}

async fn converse(stream: TcpStream, peer: SocketAddr, router: Router, stopping: watch::Receiver<bool>) {
    let requests = Arc::new(Requests::default());
    let heard = requests.clone();

    let service = service_fn(move |mut request: Request<Incoming>| {
        let open = Open::new(&heard);

        request.extensions_mut().insert(ConnectInfo(peer));

        let answer = router.clone().call(request);

        async move { answer.await.map(|answer| answer.map(|body| Answer { body, _kept: open })) }
    });

    let mut builder = Builder::new(TokioExecutor::new());

    builder.http1().timer(TokioTimer::new()).header_read_timeout(NEXT_REQUEST);
    builder.http2().timer(TokioTimer::new()).keep_alive_interval(PING);

    let stream = Watched {
        stream,
        stalled: None,
    };
    let mut connection = pin!(builder.serve_connection(TokioIo::new(stream), service));

    let asked = tokio::select! {
        _ = connection.as_mut() => return,
        asked = quiet(&requests) => asked,
        () = told(stopping) => true,
    };

    if !asked {
        return;
    }

    connection.as_mut().graceful_shutdown();

    let _ = timeout(FIRST_REQUEST, connection).await;
}

/// Answers `most` connections at the same time, or any number for zero. The next ones wait to be accepted. When the server
/// stops, the open requests have a moment to end.
pub async fn serve(listener: TcpListener, router: Router, most: usize, stopping: watch::Receiver<bool>) {
    let mut listener = without_delay(listener);
    let most = if most == 0 { Semaphore::MAX_PERMITS } else { most.min(Semaphore::MAX_PERMITS) };
    let slots = Arc::new(Semaphore::new(most));
    let (open, mut closed) = mpsc::channel::<Infallible>(1);

    let accepting = async {
        while let Ok(slot) = slots.clone().acquire_owned().await {
            let (stream, peer) = listener.accept().await;
            let (router, stopping, open) = (router.clone(), stopping.clone(), open.clone());

            tokio::spawn(async move {
                converse(stream, peer, router, stopping).await;
                drop((slot, open));
            });
        }
    };

    tokio::select! {
        () = accepting => {}
        () = told(stopping.clone()) => {}
    }

    drop((listener, open));

    let _ = timeout(LAST_ANSWERS, closed.recv()).await;
}

#[cfg(test)]
mod tests {
    use axum::routing::get;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::task::JoinHandle;
    use tokio::time::Instant;

    use super::*;

    const REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: test\r\n\r\n";
    const LARGE: usize = 64 << 20;

    async fn start(most: usize) -> SocketAddr {
        start_until(most, watch::channel(false).1).await.0
    }

    async fn start_until(most: usize, stopping: watch::Receiver<bool>) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let slow = || async {
            sleep(Duration::from_millis(500)).await;

            "late"
        };

        let router = Router::new()
            .route("/", get(|| async { "here" }))
            .route("/slow", get(slow))
            .route("/large", get(|| async { vec![0u8; LARGE] }));

        (address, tokio::spawn(serve(listener, router, most, stopping)))
    }

    #[tokio::test]
    async fn a_stop_lets_the_open_requests_end() {
        let (stop, stopping) = watch::channel(false);
        let (address, served) = start_until(0, stopping).await;
        let mut idle = TcpStream::connect(address).await.unwrap();
        let mut busy = TcpStream::connect(address).await.unwrap();
        let mut answer = String::new();

        assert!(ask(&mut idle).await.ends_with("here"));

        busy.write_all(b"GET /slow HTTP/1.1\r\nHost: test\r\n\r\n").await.unwrap();
        sleep(Duration::from_millis(100)).await;
        stop.send(true).unwrap();
        busy.read_to_string(&mut answer).await.unwrap();

        assert!(answer.ends_with("late"), "{answer}");

        timeout(Duration::from_secs(2), served).await.unwrap().unwrap();

        assert!(TcpStream::connect(address).await.is_err());
    }

    async fn ask(client: &mut TcpStream) -> String {
        let mut answer = [0; 1024];

        client.write_all(REQUEST).await.unwrap();

        let size = client.read(&mut answer).await.unwrap();

        String::from_utf8_lossy(&answer[..size]).into_owned()
    }

    #[tokio::test]
    async fn accepted_connections_have_no_delay() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut listener = without_delay(listener);

        let (client, (accepted, _)) = tokio::join!(TcpStream::connect(address), listener.accept());

        assert!(client.is_ok());
        assert!(accepted.nodelay().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_asks_nothing_is_closed() {
        let address = start(0).await;

        for sent in ["", "PRI * HT", "GET / HTTP/1.1\r\nHost:"] {
            let mut client = TcpStream::connect(address).await.unwrap();
            let mut answer = Vec::new();

            client.write_all(sent.as_bytes()).await.unwrap();

            let _ = client.read_to_end(&mut answer).await;

            assert!(!answer.starts_with(b"HTTP/1.1 200"), "{sent:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_that_nobody_reads_is_given_up() {
        let address = start(0).await;
        let mut client = TcpStream::connect(address).await.unwrap();
        let mut start = [0; 15];
        let mut answer = Vec::new();

        client.write_all(b"GET /large HTTP/1.1\r\nHost: test\r\n\r\n").await.unwrap();
        client.read_exact(&mut start).await.unwrap();

        assert_eq!(&start, b"HTTP/1.1 200 OK");

        sleep(STALLED * 3).await;

        let _ = client.read_to_end(&mut answer).await;

        assert!(answer.len() < LARGE, "{}", answer.len());
    }

    #[tokio::test(start_paused = true)]
    async fn an_idle_http2_connection_is_closed() {
        const PING_FRAME: u8 = 6;
        const GO_AWAY: u8 = 7;

        let address = start(0).await;
        let mut client = TcpStream::connect(address).await.unwrap();
        let started = Instant::now();
        let mut frames = Vec::new();

        client.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n").await.unwrap();
        client.write_all(&[0, 0, 0, 4, 0, 0, 0, 0, 0]).await.unwrap();
        client.write_all(&[0, 0, 3, 1, 5, 0, 0, 0, 1, 0x82, 0x86, 0x84]).await.unwrap();

        loop {
            let mut head = [0; 9];

            if client.read_exact(&mut head).await.is_err() {
                break;
            }

            let mut payload = vec![0; u32::from_be_bytes([0, head[0], head[1], head[2]]) as usize];

            client.read_exact(&mut payload).await.unwrap();
            frames.push(head[3]);

            if head[3] == PING_FRAME && head[4] == 0 {
                head[4] = 1;

                let _ = client.write_all(&[&head[..], &payload].concat()).await;
            }
        }

        assert!(frames.contains(&PING_FRAME) && frames.contains(&GO_AWAY), "{frames:?}");
        assert!(started.elapsed() >= NEXT_REQUEST, "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn a_connection_over_the_limit_waits_for_a_place() {
        let address = start(1).await;
        let mut first = TcpStream::connect(address).await.unwrap();

        assert!(ask(&mut first).await.ends_with("here"));
        assert!(ask(&mut first).await.ends_with("here"));

        let mut second = TcpStream::connect(address).await.unwrap();

        assert!(timeout(Duration::from_millis(300), ask(&mut second)).await.is_err());

        drop(first);

        let mut answer = [0; 15];

        timeout(Duration::from_secs(10), second.read_exact(&mut answer)).await.unwrap().unwrap();

        assert_eq!(&answer, b"HTTP/1.1 200 OK");
    }
}
