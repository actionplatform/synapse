use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::{pin, Pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::{ConnectInfo, Request};
use axum::serve::{Listener, ListenerExt, TapIo};
use axum::Router;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::{sleep, Sleep};
use tower_service::Service;

const FIRST_REQUEST: Duration = Duration::from_secs(30);
/// Longer than the usual proxies keep an idle connection, so that they are the ones that close it.
const NEXT_REQUEST: Duration = Duration::from_secs(120);
const STALLED: Duration = Duration::from_secs(120);
const PING: Duration = Duration::from_secs(60);

/// Sends small answers at once, without waiting for the client to acknowledge the earlier ones.
fn without_delay(listener: TcpListener) -> TapIo<TcpListener, fn(&mut TcpStream)> {
    listener.tap_io(|stream| {
        if let Err(error) = stream.set_nodelay(true) {
            eprintln!("could not set TCP_NODELAY: {error}");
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

async fn converse(stream: TcpStream, peer: SocketAddr, router: Router) {
    let asked = Arc::new(AtomicBool::new(false));
    let heard = asked.clone();

    let service = service_fn(move |mut request: Request<Incoming>| {
        heard.store(true, Ordering::Relaxed);
        request.extensions_mut().insert(ConnectInfo(peer));

        router.clone().call(request)
    });

    let mut builder = Builder::new(TokioExecutor::new());

    builder.http1().timer(TokioTimer::new()).header_read_timeout(NEXT_REQUEST);
    builder.http2().timer(TokioTimer::new()).keep_alive_interval(PING);

    let stream = Watched {
        stream,
        stalled: None,
    };
    let mut connection = pin!(builder.serve_connection(TokioIo::new(stream), service));

    tokio::select! {
        _ = connection.as_mut() => return,
        () = sleep(FIRST_REQUEST) => {}
    }

    if asked.load(Ordering::Relaxed) {
        let _ = connection.await;
    }
}

/// Answers `most` connections at the same time, or any number for zero. The next ones wait to be accepted.
pub async fn serve(listener: TcpListener, router: Router, most: usize) {
    let mut listener = without_delay(listener);
    let most = if most == 0 { Semaphore::MAX_PERMITS } else { most.min(Semaphore::MAX_PERMITS) };
    let slots = Arc::new(Semaphore::new(most));

    while let Ok(slot) = slots.clone().acquire_owned().await {
        let (stream, peer) = listener.accept().await;
        let router = router.clone();

        tokio::spawn(async move {
            converse(stream, peer, router).await;
            drop(slot);
        });
    }
}

#[cfg(test)]
mod tests {
    use axum::routing::get;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::timeout;

    use super::*;

    const REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: test\r\n\r\n";
    const LARGE: usize = 64 << 20;

    async fn start(most: usize) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().route("/", get(|| async { "here" })).route("/large", get(|| async { vec![0u8; LARGE] }));

        tokio::spawn(serve(listener, router, most));

        address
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
        let mut answer = Vec::new();

        client.write_all(b"GET /large HTTP/1.1\r\nHost: test\r\n\r\n").await.unwrap();
        sleep(STALLED * 3).await;

        let _ = client.read_to_end(&mut answer).await;

        assert!(answer.len() < LARGE, "{}", answer.len());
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
