use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use http::StatusCode;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, timeout, Instant};

use crate::artifacts::Place;
use crate::limits::Denied;

const NOT_SAVED: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "the state could not be saved");
const BUSY: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many changes wait to be saved, try again");
const NOT_READ: Denied = (StatusCode::SERVICE_UNAVAILABLE, "the database does not answer, try again");
const PAUSE: Duration = Duration::from_millis(50);
/// What a change takes besides its texts and files.
const CHANGE_BYTES: u64 = 512;

pub enum Change {
    /// Changes saved in one transaction.
    Together(Vec<Change>),
    Cluster {
        cluster: String,
        email: Option<String>,
        password: Option<String>,
        join_token: Option<String>,
    },
    Session {
        cluster: String,
        id: String,
        expires: u64,
    },
    DropSession {
        id: String,
    },
    DropSessions {
        cluster: String,
    },
    ForgetSessions {
        before: u64,
    },
    Application {
        cluster: String,
        name: String,
        digest: String,
        rules: String,
        created: SystemTime,
        day: u64,
        spent_ms: u64,
    },
    DropApplication {
        cluster: String,
        name: String,
    },
    NewWorkflow {
        cluster: String,
        id: String,
        spec: String,
        progress: String,
        created: SystemTime,
    },
    Workflow {
        cluster: String,
        id: String,
        progress: String,
        changed: SystemTime,
    },
    DropWorkflow {
        cluster: String,
        id: String,
    },
    Node {
        cluster: String,
        key: String,
        revoked: bool,
        drained: bool,
        /// JSON, or nothing for a node without limits.
        limits: Option<String>,
        /// JSON, or nothing for a node that was never asked to install.
        installs: Option<String>,
        seen: u64,
    },
    ForgetNodes {
        before: u64,
    },
    Module {
        cluster: String,
        sha: String,
        bytes: Bytes,
        used: SystemTime,
    },
    UseModule {
        cluster: String,
        sha: String,
        used: SystemTime,
    },
    DropModule {
        cluster: String,
        sha: String,
    },
    NewTask {
        cluster: String,
        id: u64,
        job: String,
        spec: String,
        status: &'static str,
        max_attempts: u32,
        changed: SystemTime,
        events: String,
    },
    Task {
        cluster: String,
        id: u64,
        status: &'static str,
        attempts: u32,
        max_attempts: u32,
        losses: u32,
        retry_at: Option<SystemTime>,
        quarantined: bool,
        votes: String,
        node: Option<String>,
        elapsed_ms: Option<u64>,
        outcome: Option<String>,
        changed: SystemTime,
        started: Option<SystemTime>,
        events: String,
        /// JSON of the node that runs the task, or nothing for a task that does not run.
        lease: Option<String>,
    },
    File {
        cluster: String,
        task: u64,
        direction: &'static str,
        name: String,
        bytes: Bytes,
    },
    /// Deletes what a task returned, except its log.
    DropOutputs {
        cluster: String,
        task: u64,
    },
    Trust {
        cluster: String,
        node: String,
        module: String,
        valid: u64,
        invalid: u64,
    },
    DropTrust {
        cluster: String,
        node: String,
    },
    DropJob {
        cluster: String,
        job: String,
    },
}

/// A row that memory holds in full and can send to the database again.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Task(u64),
    Workflow(String),
    Module(String),
}

/// What the database refused, by cluster.
pub type Lost = (String, Item);

impl Change {
    /// The rows that this change would have written, among those that can be sent again.
    pub fn items(&self) -> Vec<Lost> {
        let (cluster, item) = match self {
            Self::Together(changes) => return changes.iter().flat_map(Self::items).collect(),
            Self::NewTask { cluster, id, .. } | Self::Task { cluster, id, .. } => (cluster, Item::Task(*id)),
            Self::File { cluster, task, .. } => (cluster, Item::Task(*task)),
            Self::NewWorkflow { cluster, id, .. } | Self::Workflow { cluster, id, .. } => (cluster, Item::Workflow(id.clone())),
            Self::Module { cluster, sha, .. } => (cluster, Item::Module(sha.clone())),
            _ => return Vec::new(),
        };

        vec![(cluster.clone(), item)]
    }

    pub fn parts(&self) -> &[Change] {
        match self {
            Self::Together(changes) => changes,
            change => std::slice::from_ref(change),
        }
    }

    fn size(&self) -> u64 {
        let held = match self {
            Self::Together(changes) => return changes.iter().map(Self::size).sum(),
            Self::Module { bytes, .. } | Self::File { bytes, .. } => bytes.len(),
            Self::NewTask { spec, events, .. } => spec.len() + events.len(),
            Self::Task {
                votes,
                events,
                lease,
                ..
            } => votes.len() + events.len() + lease.as_ref().map_or(0, String::len),
            Self::NewWorkflow { spec, progress, .. } => spec.len() + progress.len(),
            Self::Workflow { progress, .. } => progress.len(),
            _ => 0,
        };

        held as u64 + CHANGE_BYTES
    }
}

/// The request a change comes from, or nothing for the work of the server itself.
pub type Origin = Option<u64>;

pub enum Message {
    Change {
        change: Box<Change>,
        origin: Origin,
        at: Instant,
    },
    Flush(oneshot::Sender<bool>, Origin),
    /// Asks whether the database answers.
    Check(oneshot::Sender<bool>),
    /// Asks for the bytes of a file.
    Read(Place, oneshot::Sender<Option<Bytes>>),
}

impl Message {
    fn size(&self) -> u64 {
        match self {
            Self::Change { change, .. } => change.size(),
            Self::Flush(..) | Self::Check(_) | Self::Read(..) => 0,
        }
    }

    fn at(&self) -> Option<Instant> {
        match self {
            Self::Change { at, .. } => Some(*at),
            Self::Flush(..) | Self::Check(_) | Self::Read(..) => None,
        }
    }
}

/// The changes that are not saved yet.
#[derive(Debug, Default)]
pub struct Backlog {
    pub changes: u64,
    pub bytes: u64,
    pub age: Duration,
}

#[derive(Default)]
struct Waiting {
    changes: AtomicU64,
    bytes: AtomicU64,
    /// When the oldest change that the writer holds was made.
    oldest: Mutex<Option<Instant>>,
}

impl Waiting {
    fn since(&self, oldest: Option<Instant>) {
        *self.oldest.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = oldest;
    }
}

/// The messages for the database writer.
pub struct Inbox {
    receive: mpsc::UnboundedReceiver<Message>,
    waiting: Arc<Waiting>,
    /// The changes and the bytes of the last batch.
    taken: (u64, u64),
}

impl Inbox {
    /// Waits for a message, then takes those that came with it, up to `most` messages or until they hold `bytes`. What the
    /// call before returned counts as saved.
    pub async fn receive(&mut self, messages: &mut Vec<Message>, most: usize, bytes: u64) -> usize {
        let (changes, saved) = std::mem::take(&mut self.taken);

        self.waiting.changes.fetch_sub(changes, Ordering::Relaxed);
        self.waiting.bytes.fetch_sub(saved, Ordering::Relaxed);
        self.waiting.since(None);

        let mut next = self.receive.recv().await;
        let mut received = 0;

        while let Some(message) = next {
            if let Some(at) = message.at() {
                if self.taken.0 == 0 {
                    self.waiting.since(Some(at));
                }

                self.taken.0 += 1;
            }

            self.taken.1 += message.size();
            received += 1;
            messages.push(message);

            if received >= most || self.taken.1 >= bytes {
                break;
            }

            next = self.receive.try_recv().ok();
        }

        received
    }
}

#[derive(Clone)]
struct Queue {
    send: mpsc::UnboundedSender<Message>,
    waiting: Arc<Waiting>,
}

/// The origin of the rows that are sent again. They are not sent a third time.
const REPAIR: u64 = 0;

static REQUESTS: AtomicU64 = AtomicU64::new(1);

tokio::task_local! {
    static REQUEST: u64;
}

fn origin() -> Origin {
    REQUEST.try_with(|request| *request).ok()
}

/// Ties the changes of some work together, so a refused one fails only the work that made it.
pub async fn scoped<T>(work: impl Future<Output = T>) -> T {
    REQUEST.scope(REQUESTS.fetch_add(1, Ordering::Relaxed), work).await
}

/// Sends rows again after the database refused them.
pub fn repairing<T>(work: impl FnOnce() -> T) -> T {
    REQUEST.sync_scope(REPAIR, work)
}

pub fn is_repair(origin: Origin) -> bool {
    origin == Some(REPAIR)
}

/// Sends every change of the state to the database writer, in order. Does nothing when the state lives in memory.
#[derive(Clone, Default)]
pub struct Journal(Option<Queue>);

impl Journal {
    pub fn open() -> (Self, Inbox) {
        let (send, receive) = mpsc::unbounded_channel();
        let waiting = Arc::new(Waiting::default());

        let inbox = Inbox {
            receive,
            waiting: waiting.clone(),
            taken: (0, 0),
        };

        (Self(Some(Queue { send, waiting })), inbox)
    }

    /// Waits while more than `most` bytes of changes are not saved yet, for as long as `patience`.
    pub async fn room(&self, most: u64, patience: Duration) -> Result<(), Denied> {
        let Some(queue) = &self.0 else {
            return Ok(());
        };

        let deadline = Instant::now() + patience;

        while queue.waiting.bytes.load(Ordering::Relaxed) > most {
            if Instant::now() >= deadline {
                return Err(BUSY);
            }

            sleep(PAUSE).await;
        }

        Ok(())
    }

    pub fn record(&self, change: impl FnOnce() -> Change) {
        if let Some(queue) = &self.0 {
            let message = Message::Change {
                change: Box::new(change()),
                origin: origin(),
                at: Instant::now(),
            };

            queue.waiting.changes.fetch_add(1, Ordering::Relaxed);
            queue.waiting.bytes.fetch_add(message.size(), Ordering::Relaxed);

            let _ = queue.send.send(message);
        }
    }

    pub fn backlog(&self) -> Backlog {
        let Some(Queue { waiting, .. }) = &self.0 else {
            return Backlog::default();
        };

        let oldest = *waiting.oldest.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        Backlog {
            changes: waiting.changes.load(Ordering::Relaxed),
            bytes: waiting.bytes.load(Ordering::Relaxed),
            age: oldest.map_or(Duration::ZERO, |oldest| oldest.elapsed()),
        }
    }

    /// Whether the database answers within `patience`. A state in memory always does.
    pub async fn answers(&self, patience: Duration) -> bool {
        let Some(queue) = &self.0 else {
            return true;
        };

        let (done, wait) = oneshot::channel();
        let _ = queue.send.send(Message::Check(done));

        matches!(timeout(patience, wait).await, Ok(Ok(true)))
    }

    /// Reads a file that only the database holds, or nothing when it is gone.
    pub async fn read(&self, place: Place, patience: Duration) -> Result<Option<Bytes>, Denied> {
        let Some(queue) = &self.0 else {
            return Ok(None);
        };

        let (done, wait) = oneshot::channel();
        let _ = queue.send.send(Message::Read(place, done));

        match timeout(patience, wait).await {
            Ok(Ok(found)) => Ok(found),
            _ => Err(NOT_READ),
        }
    }

    /// Waits until every change recorded so far is written. It fails when the database refused one of this request.
    pub async fn saved(&self) -> Result<(), Denied> {
        let Some(queue) = &self.0 else {
            return Ok(());
        };

        let (done, wait) = oneshot::channel();
        let _ = queue.send.send(Message::Flush(done, origin()));

        match wait.await {
            Ok(true) => Ok(()),
            _ => Err(NOT_SAVED),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATIENCE: Duration = Duration::from_secs(30);

    fn module(size: usize) -> Change {
        Change::Module {
            cluster: "cluster".into(),
            sha: "sha".into(),
            bytes: vec![0; size].into(),
            used: SystemTime::now(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn new_work_waits_until_the_changes_before_it_are_saved() {
        let (journal, mut inbox) = Journal::open();

        journal.room(1000, PATIENCE).await.unwrap();
        journal.record(|| Change::Together(vec![module(1000), module(1000)]));

        assert_eq!(journal.room(1000, PATIENCE).await, Err(BUSY));

        let mut messages = Vec::new();

        assert_eq!(inbox.receive(&mut messages, 10, u64::MAX).await, 1);
        assert_eq!(journal.room(1000, PATIENCE).await, Err(BUSY));

        messages.clear();
        journal.record(|| module(10));

        assert_eq!(inbox.receive(&mut messages, 10, u64::MAX).await, 1);
        assert_eq!(journal.room(1000, PATIENCE).await, Ok(()));
    }

    #[tokio::test(start_paused = true)]
    async fn the_backlog_tells_how_much_waits_and_for_how_long() {
        let (journal, mut inbox) = Journal::open();
        let mut messages = Vec::new();

        journal.record(|| module(1000));
        sleep(Duration::from_secs(3)).await;
        journal.record(|| module(1000));

        assert_eq!(inbox.receive(&mut messages, 1, u64::MAX).await, 1);

        sleep(Duration::from_secs(4)).await;

        let backlog = journal.backlog();

        assert_eq!((backlog.changes, backlog.age), (2, Duration::from_secs(7)));
        assert!(backlog.bytes >= 2000);

        inbox.receive(&mut messages, 1, u64::MAX).await;

        let backlog = journal.backlog();

        assert_eq!((backlog.changes, backlog.age), (1, Duration::from_secs(4)));
        assert!(!journal.answers(PATIENCE).await);
    }

    #[tokio::test]
    async fn large_changes_are_taken_in_smaller_groups() {
        let (journal, mut inbox) = Journal::open();
        let mut messages = Vec::new();

        for _ in 0..5 {
            journal.record(|| module(1000));
        }

        assert_eq!(inbox.receive(&mut messages, 10, 2000).await, 2);
        assert_eq!(inbox.receive(&mut messages, 2, u64::MAX).await, 2);
        assert_eq!(inbox.receive(&mut messages, 10, u64::MAX).await, 1);

        drop(journal);

        assert_eq!(inbox.receive(&mut messages, 10, u64::MAX).await, 0);
    }

    #[tokio::test]
    async fn a_state_in_memory_always_has_room() {
        let journal = Journal::default();

        journal.record(|| module(1000));

        assert_eq!(journal.room(0, PATIENCE).await, Ok(()));
        assert!(journal.answers(PATIENCE).await);
    }
}
