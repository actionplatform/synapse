use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::Duration;

use reqwest::blocking::Client;
use sentry::types::Dsn;
use sentry::{Envelope, Transport};

const AGENT: &str = concat!("synapse-telemetry/", env!("CARGO_PKG_VERSION"));
const QUEUE: usize = 30;
const TIMEOUT: Duration = Duration::from_secs(10);

static DROPPED: AtomicU64 = AtomicU64::new(0);

/// The reports that were not sent because too many waited.
pub fn dropped() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}

enum Message {
    Send(Box<Envelope>),
    Flush(SyncSender<()>),
}

/// Sends the reports on a thread of its own, with the HTTP client the programs already have. A report that finds
/// the queue full is dropped.
pub struct Sender {
    queue: SyncSender<Message>,
}

impl Sender {
    pub fn new(dsn: &Dsn) -> Self {
        let url = dsn.envelope_api_url().to_string();
        let auth = dsn.to_auth(Some(AGENT)).to_string();
        let (queue, inbox) = mpsc::sync_channel(QUEUE);

        thread::spawn(move || send_all(inbox, &url, &auth));

        Self { queue }
    }
}

fn send_all(inbox: Receiver<Message>, url: &str, auth: &str) {
    let mut client = None;

    for message in inbox {
        match message {
            Message::Send(envelope) => {
                if client.is_none() {
                    client = Client::builder().timeout(TIMEOUT).user_agent(AGENT).build().ok();
                }

                let Some(client) = &client else {
                    continue;
                };

                let mut body = Vec::new();

                if envelope.to_writer(&mut body).is_ok() {
                    let _ = client.post(url).header("X-Sentry-Auth", auth).body(body).send();
                }
            }
            Message::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

impl Transport for Sender {
    fn send_envelope(&self, envelope: Envelope) {
        if self.queue.try_send(Message::Send(Box::new(envelope))).is_err() {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        let (done, sent) = mpsc::sync_channel(1);

        self.queue.try_send(Message::Flush(done)).is_ok() && sent.recv_timeout(timeout).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn a_report_that_finds_the_queue_full_is_counted() {
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = silent.local_addr().unwrap();
        let sender = Sender::new(&format!("http://public@{address}/1").parse().unwrap());

        for _ in 0..QUEUE + 5 {
            sender.send_envelope(Envelope::new());
        }

        assert!(dropped() >= 4);
    }
}
