use std::sync::Arc;
use std::time::Duration;

use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const IMPLICIT_TLS_PORT: u16 = 465;
const PATIENCE: Duration = Duration::from_secs(20);
/// Messages sent at the same time, each one on a thread of its own.
const SENDING: usize = 4;
/// Messages that wait for a thread or have one.
const QUEUED: usize = 64;
const SUBJECT: &str = "Reset your Synapse password";

type Send = dyn Fn(&str, &str) -> Result<(), String> + std::marker::Send + Sync;

/// Where the recovery links point and how they reach the owner of an email.
#[derive(Clone)]
pub struct Mail {
    dashboard: String,
    send: Arc<Send>,
    sending: Arc<Semaphore>,
    queued: Arc<Semaphore>,
}

/// An SMTP server that is only used over TLS.
pub struct Smtp {
    pub host: String,
    pub port: u16,
    pub login: Option<(String, String)>,
    pub from: String,
}

impl Smtp {
    fn transport(self) -> Result<SmtpTransport, String> {
        let relay = match self.port {
            IMPLICIT_TLS_PORT => SmtpTransport::relay(&self.host),
            _ => SmtpTransport::starttls_relay(&self.host),
        };

        let mut builder = relay.map_err(|error| error.to_string())?.port(self.port).timeout(Some(PATIENCE));

        if let Some((user, password)) = self.login {
            builder = builder.credentials(Credentials::new(user, password));
        }

        Ok(builder.build())
    }
}

impl Mail {
    /// `send` receives the address and the text of each message.
    pub fn new(
        dashboard: &str,
        send: impl Fn(&str, &str) -> Result<(), String> + std::marker::Send + Sync + 'static,
    ) -> Result<Self, String> {
        let dashboard = dashboard.trim_end_matches('/');

        if !dashboard.starts_with("https://") && !dashboard.starts_with("http://") {
            return Err("the address of the dashboard must start with https:// or http://".into());
        }

        Ok(Self {
            dashboard: dashboard.to_string(),
            send: Arc::new(send),
            sending: Arc::new(Semaphore::new(SENDING)),
            queued: Arc::new(Semaphore::new(QUEUED)),
        })
    }

    pub fn smtp(dashboard: &str, smtp: Smtp) -> Result<Self, String> {
        let from: Mailbox = smtp.from.parse().map_err(|_| "the sender is not an email address")?;
        let transport = smtp.transport()?;

        Self::new(dashboard, move |to, text| {
            let message = Message::builder()
                .from(from.clone())
                .to(to.parse().map_err(|_| "the recipient is not an email address")?)
                .subject(SUBJECT)
                .body(text.to_string())
                .map_err(|error| error.to_string())?;

            transport.send(&message).map(drop).map_err(|error| error.to_string())
        })
    }

    /// A place in the queue of messages, or nothing when it is full.
    pub fn place(&self) -> Option<OwnedSemaphorePermit> {
        self.queued.clone().try_acquire_owned().ok()
    }

    /// Runs `work`, which sends a message, on a thread that may wait for the SMTP server.
    pub async fn deliver(&self, place: OwnedSemaphorePermit, work: impl FnOnce() + std::marker::Send + 'static) {
        let Ok(turn) = self.sending.clone().acquire_owned().await else {
            return;
        };

        let _ = tokio::task::spawn_blocking(move || {
            work();
            drop((turn, place));
        })
        .await;
    }

    /// The token goes after `#`, so that browsers send it to no server and proxies cannot log it.
    pub fn recover(&self, email: &str, token: &str) -> Result<(), String> {
        let text = format!(
            "Someone asked to reset the password of your Synapse cluster.\n\n\
             Open this link to choose a new one. It works once and for 30 minutes:\n\n\
             {}/reset#{token}\n\n\
             If it was not you, ignore this message. Your password did not change.\n",
            self.dashboard
        );

        (self.send)(email, &text)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn a_server_without_tls_gets_neither_the_login_nor_the_message() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let heard = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut lines = Vec::new();

            stream.write_all(b"220 test\r\n").unwrap();

            for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                let Ok(line) = line else {
                    break;
                };

                let answer: &[u8] =
                    if line.starts_with("EHLO") { b"250-test\r\n250 AUTH PLAIN LOGIN\r\n" } else { b"250 ok\r\n" };

                lines.push(line);

                if stream.write_all(answer).is_err() {
                    break;
                }
            }

            lines
        });

        let smtp = Smtp {
            host: "127.0.0.1".into(),
            port,
            login: Some(("user".into(), "secret".into())),
            from: "synapse@example.com".into(),
        };
        let mail = Mail::smtp("https://synapse.example.com", smtp).unwrap();

        assert!(mail.recover("ana@example.com", "token").is_err());

        let lines = heard.join().unwrap();

        assert!(lines.iter().all(|line| !line.starts_with("AUTH") && !line.starts_with("MAIL")), "{lines:?}");
    }

    #[tokio::test]
    async fn only_a_few_messages_are_sent_at_the_same_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mail = Mail::new("https://synapse.example.com", |_, _| Ok(())).unwrap();
        let (active, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut deliveries = Vec::new();

        while let Some(place) = mail.place() {
            let (mail, active, most) = (mail.clone(), active.clone(), most.clone());

            deliveries.push(tokio::spawn(async move {
                let work = move || {
                    most.fetch_max(active.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(5));
                    active.fetch_sub(1, Ordering::SeqCst);
                };

                mail.deliver(place, work).await;
            }));
        }

        assert_eq!(deliveries.len(), QUEUED);

        for delivery in deliveries {
            delivery.await.unwrap();
        }

        assert!((1..=SENDING).contains(&most.load(Ordering::SeqCst)));
        assert!(mail.place().is_some());
    }

    #[test]
    fn the_address_of_the_dashboard_is_checked() {
        assert!(Mail::new("synapse.example.com", |_, _| Ok(())).is_err());
    }
}
