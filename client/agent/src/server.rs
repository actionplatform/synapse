use std::io::{self, Read};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::Result;
use synapse_link::{Late, Link, Watch};
use synapse_protocol::{Assignment, Attempt, Client, Rejected};

/// How long HTTP does the work after gRPC broke, and after it never worked.
const PAUSE: Duration = Duration::from_secs(10);
const LONG_PAUSE: Duration = Duration::from_secs(600);

/// The size of an output and its bytes.
pub type Content = (u64, Box<dyn Read + Send>);

#[derive(Default)]
struct Way {
    link: Option<Arc<Link>>,
    worked: bool,
    closed_until: Option<Instant>,
}

/// The way to the server: gRPC for work, logs and files where it passes, and the HTTP API for the rest.
pub struct Server {
    http: Arc<Client>,
    /// HTTP connections apart from the ones of the transfers.
    side: Arc<Client>,
    way: Arc<Mutex<Way>>,
}

fn unavailable(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_none_or(|rejected| rejected.status.as_u16() == 503)
}

fn copy(client: &Client) -> Result<Client> {
    let copy = Client::new(client.base(), client.token())?;

    Ok(match client.identity() {
        Some(identity) => copy.with_identity(identity),
        None => copy,
    })
}

impl Server {
    pub fn new(http: Client) -> Result<Self> {
        Ok(Self {
            side: Arc::new(copy(&http)?),
            http: Arc::new(http),
            way: Arc::default(),
        })
    }

    /// The same way over the other HTTP connections, which every task shares, so that a slow transfer does not hold a
    /// heartbeat.
    pub fn beside(&self) -> Self {
        Self {
            http: self.side.clone(),
            side: self.side.clone(),
            way: self.way.clone(),
        }
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    fn way(&self) -> MutexGuard<'_, Way> {
        self.way.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Follows what the server said when the agent registered.
    pub fn speaks_grpc(&self, speaks: bool) {
        let mut way = self.way();

        way.closed_until = None;

        if !speaks {
            way.link = None;
        } else if way.link.is_none() {
            let identity = self.http.identity();

            way.link = identity.and_then(|identity| Link::new(self.http.base(), self.http.token(), identity).ok()).map(Arc::new);
        }
    }

    fn link(&self) -> Option<Arc<Link>> {
        let way = self.way();

        way.link.clone().filter(|_| way.closed_until.is_none_or(|until| Instant::now() >= until))
    }

    fn passed(&self) {
        let mut way = self.way();

        way.closed_until = None;

        if !std::mem::replace(&mut way.worked, true) {
            tracing::info!("work, logs and files go over gRPC");
        }
    }

    fn broke(&self, error: &anyhow::Error) {
        let mut way = self.way();

        if way.closed_until.is_some_and(|until| Instant::now() < until) {
            return;
        }

        let pause = if std::mem::take(&mut way.worked) { PAUSE } else { LONG_PAUSE };

        way.closed_until = Some(Instant::now() + pause);
        tracing::info!("work, logs and files go over HTTP for {}s: {error:#}", pause.as_secs());
    }

    /// Tries gRPC and then HTTP. Both follow the same rules, so a refusal of the first is the answer.
    fn call<T>(&self, grpc: impl FnOnce(&Link) -> Result<T>, http: impl FnOnce(&Client) -> Result<T>) -> Result<T> {
        let Some(link) = self.link() else {
            return http(&self.http);
        };

        self.settle(grpc(&link), http)
    }

    /// Takes the answer of gRPC, or asks over HTTP when there was none.
    fn settle<T>(&self, answer: Result<T>, http: impl FnOnce(&Client) -> Result<T>) -> Result<T> {
        match answer {
            Err(error) if unavailable(&error) => {
                if !error.is::<Rejected>() {
                    self.broke(&error);
                }

                http(&self.http)
            }
            answer => {
                self.passed();

                answer
            }
        }
    }

    pub fn next(&self, agent_id: &str) -> Result<Option<Assignment>> {
        self.call(|link| link.next(agent_id), |http| http.next(agent_id))
    }

    /// Ends within `limit`: gRPC gets the first half of it, and HTTP the rest.
    pub fn heartbeat(&self, task_id: u64, agent_id: &str, attempt_id: u64, limit: Duration) -> Result<()> {
        let deadline = Instant::now() + limit;
        let http =
            |http: &Client| http.heartbeat(task_id, agent_id, attempt_id, deadline.saturating_duration_since(Instant::now()));

        let Some(link) = self.link() else {
            return http(&self.http);
        };

        match link.heartbeat(task_id, agent_id, attempt_id, limit / 2) {
            Err(error) if error.is::<Late>() => http(&self.http),
            answer => self.settle(answer, http),
        }
    }

    /// Sets `lost` as soon as the server takes the attempt back, where the way allows it.
    pub fn watch(&self, task_id: u64, attempt_id: u64, lost: &Arc<AtomicBool>) -> Option<Watch> {
        self.way().link.as_ref().map(|link| link.watch(task_id, attempt_id, lost.clone()))
    }

    pub fn append_log(&self, task_id: u64, agent_id: &str, attempt_id: u64, offset: u64, bytes: Vec<u8>) -> Result<()> {
        self.call(
            |link| link.append_log(task_id, agent_id, attempt_id, offset, bytes.clone()),
            |http| http.append_log(task_id, agent_id, attempt_id, offset, bytes.clone()),
        )
    }

    pub fn get_module(&self, sha: &str) -> Result<Vec<u8>> {
        self.call(|link| link.get_module(sha), |http| http.get_module(sha))
    }

    pub fn get_input(&self, task_id: u64, name: &str) -> Result<Vec<u8>> {
        self.call(|link| link.get_input(task_id, name), |http| http.get_input(task_id, name))
    }

    pub fn read_files(&self, project: &str, shas: &[String]) -> Result<Vec<Vec<u8>>> {
        self.call(|link| link.read_files(project, shas), |http| http.read_files(project, shas))
    }

    /// Sends what each call of `open` gives, with its size. HTTP signs a body as a whole, so it holds all of it.
    pub fn put_output(&self, task_id: u64, attempt: &Attempt, name: &str, open: impl Fn() -> io::Result<Content>) -> Result<()> {
        self.call(
            |link| {
                let (size, content) = open()?;

                link.send_output(task_id, attempt, name, size, content)
            },
            |http| {
                let (size, content) = open()?;
                let mut bytes = Vec::with_capacity(usize::try_from(size)?);

                content.take(size).read_to_end(&mut bytes)?;

                http.put_output(task_id, Some(attempt), name, bytes)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use synapse_protocol::cluster;
    use synapse_protocol::identity::{create_nonce, Identity};

    use super::*;

    const LIMIT: Duration = Duration::from_secs(2);
    const SLACK: Duration = Duration::from_millis(700);

    /// A server that waits before it refuses each request, or never answers.
    fn troubled(wait: Option<Duration>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        thread::spawn(move || {
            for mut client in listener.incoming().flatten() {
                thread::spawn(move || {
                    let mut request = [0; 4096];

                    while let Ok(1..) = client.read(&mut request) {
                        let Some(wait) = wait else {
                            continue;
                        };

                        thread::sleep(wait);

                        let _ = client.write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n");
                    }
                });
            }
        });

        format!("http://{address}")
    }

    fn server(address: &str) -> Server {
        let key = std::env::temp_dir().join(format!("synapse-beat-{}", create_nonce()));
        let identity = Identity::load_or_create(&key).unwrap();

        std::fs::remove_file(key).unwrap();

        Server::new(Client::new(address, &cluster::create_token()).unwrap().with_identity(identity)).unwrap()
    }

    #[test]
    fn a_beat_never_outlasts_its_limit() {
        for wait in [Some(Duration::ZERO), Some(Duration::from_millis(700)), None] {
            for grpc in [false, true] {
                let server = server(&troubled(wait));

                server.speaks_grpc(grpc);

                let started = Instant::now();

                assert!(server.beside().heartbeat(1, "a-1", 1, LIMIT).is_err());
                assert!(started.elapsed() < LIMIT + SLACK, "{wait:?} {grpc}: {:?}", started.elapsed());
            }
        }
    }

    #[test]
    fn the_tasks_share_the_connections_beside() {
        let server = server("http://127.0.0.1:1");

        assert!(Arc::ptr_eq(&server.beside().http, &server.beside().http));
        assert!(!Arc::ptr_eq(&server.beside().http, &server.http));
    }
}
