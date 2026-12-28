use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::Duration;

use reqwest::blocking::Client;
use sentry::types::Dsn;
use sentry::{Envelope, Transport};

const AGENT: &str = concat!("synapse-telemetry/", env!("CARGO_PKG_VERSION"));
const QUEUE: usize = 30;
const TIMEOUT: Duration = Duration::from_secs(10);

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
        let _ = self.queue.try_send(Message::Send(Box::new(envelope)));
    }

    fn flush(&self, timeout: Duration) -> bool {
        let (done, sent) = mpsc::sync_channel(1);

        self.queue.try_send(Message::Flush(done)).is_ok() && sent.recv_timeout(timeout).is_ok()
    }
}
