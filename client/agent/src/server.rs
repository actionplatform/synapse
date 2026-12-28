use std::io::{self, Read};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::Result;
use synapse_link::{Link, Watch};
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
    http: Client,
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
    pub fn new(http: Client) -> Self {
        Self {
            http,
            way: Arc::default(),
        }
    }

    /// The same way with HTTP connections of its own, so that a slow transfer does not hold a heartbeat.
    pub fn beside(&self) -> Result<Self> {
        Ok(Self {
            http: copy(&self.http)?,
            way: self.way.clone(),
        })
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
            println!("work, logs and files go over gRPC");
        }
    }

    fn broke(&self, error: &anyhow::Error) {
        let mut way = self.way();

        if way.closed_until.is_some_and(|until| Instant::now() < until) {
            return;
        }

        let pause = if std::mem::take(&mut way.worked) { PAUSE } else { LONG_PAUSE };

        way.closed_until = Some(Instant::now() + pause);
        println!("work, logs and files go over HTTP for {}s: {error:#}", pause.as_secs());
    }

    /// Tries gRPC and then HTTP. Both follow the same rules, so a refusal of the first is the answer.
    fn call<T>(&self, grpc: impl FnOnce(&Link) -> Result<T>, http: impl FnOnce(&Client) -> Result<T>) -> Result<T> {
        let Some(link) = self.link() else {
            return http(&self.http);
        };

        match grpc(&link) {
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

    pub fn heartbeat(&self, task_id: u64, agent_id: &str, attempt_id: u64) -> Result<()> {
        self.call(|link| link.heartbeat(task_id, agent_id, attempt_id), |http| http.heartbeat(task_id, agent_id, attempt_id))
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
