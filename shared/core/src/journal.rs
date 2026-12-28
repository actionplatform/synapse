use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use http::StatusCode;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, timeout, Instant};

use crate::artifacts::Place;
use crate::jobs::{SavedTasks, Wanted};
use crate::limits::Denied;

const NOT_SAVED: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "the state could not be saved");
const BUSY: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many changes wait to be saved, try again");
const NOT_READ: Denied = (StatusCode::SERVICE_UNAVAILABLE, "the database does not answer, try again");
const PAUSE: Duration = Duration::from_millis(50);
/// What a change takes besides its texts and files.
const CHANGE_BYTES: u64 = 512;
/// What one transaction deletes of the files of a job.
const PAGE_BYTES: u64 = 16 << 20;
const PAGE_FILES: u64 = 256;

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
        events: Events,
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
        /// What the deleted files hold.
        bytes: u64,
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
    /// Deletes some of the files of a job that is about to be deleted.
    DropFiles {
        cluster: String,
        job: String,
        most: u64,
        /// What the deleted files hold.
        bytes: u64,
    },
    DropJob {
        cluster: String,
        job: String,
        /// What the files that are deleted with it hold.
        bytes: u64,
    },
}

/// The events of a task that the database may not have yet. Each one has a number that does not change.
#[derive(Default)]
pub struct Events {
    /// The oldest event that the task still has.
    pub first: u64,
    /// The number of the first of `new`.
    pub from: u64,
    /// JSON of one event each.
    pub new: Vec<String>,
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

    /// Deletes a job. Many files go first, in pages, so the changes of other clusters do not wait for all of them.
    pub fn drop_job(cluster: &str, job: &str, files: u64, bytes: u64) -> Vec<Self> {
        let pages = bytes.div_ceil(PAGE_BYTES).max(files.div_ceil(PAGE_FILES)).min(files);

        let last = |bytes| Self::DropJob {
            cluster: cluster.to_string(),
            job: job.to_string(),
            bytes,
        };

        if pages <= 1 {
            return vec![last(bytes)];
        }

        let page = |_| Self::DropFiles {
            cluster: cluster.to_string(),
            job: job.to_string(),
            most: files.div_ceil(pages),
            bytes: bytes / pages,
        };

        (0..pages).map(page).chain([last(0)]).collect()
    }

    pub fn parts(&self) -> &[Change] {
        match self {
            Self::Together(changes) => changes,
            change => std::slice::from_ref(change),
        }
    }

    /// The only cluster whose rows this writes, or nothing when it has to keep its place among all changes.
    fn lane(&self) -> Option<&str> {
        match self {
            Self::Together(changes) => {
                let first = changes.first()?.lane()?;

                changes.iter().all(|change| change.lane() == Some(first)).then_some(first)
            }
            Self::Cluster { .. } | Self::DropSession { .. } | Self::ForgetSessions { .. } | Self::ForgetNodes { .. } => None,
            Self::Session { cluster, .. }
            | Self::DropSessions { cluster }
            | Self::Application { cluster, .. }
            | Self::DropApplication { cluster, .. }
            | Self::NewWorkflow { cluster, .. }
            | Self::Workflow { cluster, .. }
            | Self::DropWorkflow { cluster, .. }
            | Self::Node { cluster, .. }
            | Self::Module { cluster, .. }
            | Self::UseModule { cluster, .. }
            | Self::DropModule { cluster, .. }
            | Self::NewTask { cluster, .. }
            | Self::Task { cluster, .. }
            | Self::File { cluster, .. }
            | Self::DropOutputs { cluster, .. }
            | Self::Trust { cluster, .. }
            | Self::DropTrust { cluster, .. }
            | Self::DropFiles { cluster, .. }
            | Self::DropJob { cluster, .. } => Some(cluster),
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
            } => votes.len() + events.new.iter().map(String::len).sum::<usize>() + lease.as_ref().map_or(0, String::len),
            Self::NewWorkflow { spec, progress, .. } => spec.len() + progress.len(),
            Self::Workflow { progress, .. } => progress.len(),
            _ => 0,
        };

        held as u64 + CHANGE_BYTES
    }

    /// The bytes that saving it writes or deletes.
    fn work(&self) -> u64 {
        match self {
            Self::Together(changes) => changes.iter().map(Self::work).sum(),
            Self::DropOutputs { bytes, .. } | Self::DropFiles { bytes, .. } | Self::DropJob { bytes, .. } => bytes + CHANGE_BYTES,
            change => change.size(),
        }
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
    /// Asks for the tasks of a job of a cluster.
    Recall(String, Wanted, oneshot::Sender<Option<SavedTasks>>),
}

impl Message {
    fn size(&self) -> u64 {
        match self {
            Self::Change { change, .. } => change.size(),
            Self::Flush(..) | Self::Check(_) | Self::Read(..) | Self::Recall(..) => 0,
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

impl Backlog {
    pub fn add(&mut self, other: &Self) {
        self.changes += other.changes;
        self.bytes += other.bytes;
        self.age = self.age.max(other.age);
    }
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

/// Requests remembered before those with nothing left to save are forgotten.
const REQUESTS_KEPT: usize = 4096;

/// A change that waits for its turn.
struct Held {
    number: u64,
    lane: Option<String>,
    size: u64,
    work: u64,
    at: Instant,
    message: Message,
}

/// The changes between two that keep their place among all.
enum Segment {
    /// One queue for each cluster, served in turn.
    Lanes {
        turns: VecDeque<String>,
        queues: HashMap<String, VecDeque<Held>>,
    },
    Alone(Box<Held>),
}

/// A message that waits until the changes before it are taken.
struct Barrier {
    number: u64,
    /// The clusters it depends on, or nothing when it depends on all.
    lanes: Option<Vec<Option<String>>>,
    message: Message,
}

/// What was received and not taken yet. The changes of one cluster keep their order, and the clusters take turns, so the
/// files of one do not hold back the others.
#[derive(Default)]
struct Pending {
    segments: VecDeque<Segment>,
    /// The numbers of the changes that wait, by cluster.
    queued: HashMap<Option<String>, VecDeque<u64>>,
    /// The clusters that each request wrote to, with the number of its last change.
    written: HashMap<u64, (u64, Vec<Option<String>>)>,
    barriers: Vec<Barrier>,
    number: u64,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.segments.is_empty() && self.barriers.is_empty()
    }

    fn add(&mut self, message: Message) {
        self.number += 1;

        let lanes = match &message {
            Message::Change { .. } => return self.hold(message),
            Message::Flush(_, origin) => origin.and_then(|request| self.written.remove(&request)).map(|(_, lanes)| lanes),
            Message::Read(Place::Task { cluster, .. } | Place::Module { cluster, .. }, _) | Message::Recall(cluster, ..) => {
                Some(vec![Some(cluster.clone()), None])
            }
            Message::Check(_) => Some(Vec::new()),
        };

        self.barriers.push(Barrier {
            number: self.number,
            lanes,
            message,
        });
    }

    fn hold(&mut self, message: Message) {
        let Message::Change { change, origin, at } = &message else {
            return;
        };

        let lane = change.lane().map(str::to_string);

        if let Some(request) = *origin {
            let (last, written) = self.written.entry(request).or_insert_with(|| (0, vec![None]));

            *last = self.number;

            if !written.contains(&lane) {
                written.push(lane.clone());
            }
        }

        self.queued.entry(lane.clone()).or_default().push_back(self.number);

        let held = Held {
            number: self.number,
            lane,
            size: message.size(),
            work: change.work(),
            at: *at,
            message,
        };

        let Some(cluster) = held.lane.clone() else {
            self.segments.push_back(Segment::Alone(Box::new(held)));

            return;
        };

        if !matches!(self.segments.back(), Some(Segment::Lanes { .. })) {
            self.segments.push_back(Segment::Lanes {
                turns: VecDeque::new(),
                queues: HashMap::new(),
            });
        }

        if let Some(Segment::Lanes { turns, queues }) = self.segments.back_mut() {
            let queue = queues.entry(cluster.clone()).or_default();

            if queue.is_empty() {
                turns.push_back(cluster);
            }

            queue.push_back(held);
        }
    }

    fn take(&mut self) -> Option<Held> {
        let held = match self.segments.front_mut()? {
            Segment::Alone(_) => match self.segments.pop_front()? {
                Segment::Alone(held) => *held,
                Segment::Lanes { .. } => return None,
            },
            Segment::Lanes { turns, queues } => {
                let cluster = turns.pop_front()?;
                let queue = queues.get_mut(&cluster)?;
                let held = queue.pop_front()?;

                if queue.is_empty() {
                    queues.remove(&cluster);
                } else {
                    turns.push_back(cluster);
                }

                if turns.is_empty() {
                    self.segments.pop_front();
                }

                held
            }
        };

        if let Some(numbers) = self.queued.get_mut(&held.lane) {
            numbers.pop_front();

            if numbers.is_empty() {
                self.queued.remove(&held.lane);
            }
        }

        Some(held)
    }

    /// Moves to `messages` those that no change holds back any more, and returns how many they are.
    fn release(&mut self, messages: &mut Vec<Message>) -> usize {
        let before = messages.len();
        let mut waiting = Vec::new();

        for barrier in std::mem::take(&mut self.barriers) {
            let earlier = |numbers: &VecDeque<u64>| numbers.front().is_some_and(|number| *number < barrier.number);

            let held = match &barrier.lanes {
                Some(lanes) => lanes.iter().filter_map(|lane| self.queued.get(lane)).any(earlier),
                None => self.queued.values().any(earlier),
            };

            if held {
                waiting.push(barrier);
            } else {
                messages.push(barrier.message);
            }
        }

        self.barriers = waiting;

        if self.segments.is_empty() {
            self.written.clear();
        } else if self.written.len() > REQUESTS_KEPT {
            let oldest = self.queued.values().filter_map(VecDeque::front).min().copied().unwrap_or_default();

            self.written.retain(|_, (last, _)| *last >= oldest);
        }

        messages.len() - before
    }

    /// When the oldest change that waits was made.
    fn oldest(&self) -> Option<Instant> {
        match self.segments.front()? {
            Segment::Alone(held) => Some(held.at),
            Segment::Lanes { queues, .. } => {
                queues.values().filter_map(VecDeque::front).min_by_key(|held| held.number).map(|held| held.at)
            }
        }
    }
}

/// The messages for the database writer.
pub struct Inbox {
    receive: mpsc::UnboundedReceiver<Message>,
    waiting: Arc<Waiting>,
    pending: Pending,
    /// The changes and the bytes of the last batch.
    taken: (u64, u64),
}

impl Inbox {
    /// Waits for a message, then takes up to `most` changes or until they write or delete `bytes`, with the messages that no longer wait
    /// for a change. Returns 0 when the journal is closed. What the call before returned counts as saved.
    pub async fn receive(&mut self, messages: &mut Vec<Message>, most: usize, bytes: u64) -> usize {
        let (changes, saved) = std::mem::take(&mut self.taken);

        self.waiting.changes.fetch_sub(changes, Ordering::Relaxed);
        self.waiting.bytes.fetch_sub(saved, Ordering::Relaxed);
        self.waiting.since(self.pending.oldest());

        if self.pending.is_empty() {
            let Some(message) = self.receive.recv().await else {
                return 0;
            };

            self.pending.add(message);
        }

        while let Ok(message) = self.receive.try_recv() {
            self.pending.add(message);
        }

        let mut received = 0;
        let mut work = 0;
        let mut oldest = self.pending.oldest();

        while received < most && work < bytes {
            let Some(held) = self.pending.take() else {
                break;
            };

            oldest = oldest.map(|oldest| oldest.min(held.at));
            self.taken.0 += 1;
            self.taken.1 += held.size;
            work += held.work;
            received += 1;
            messages.push(held.message);
        }

        self.waiting.since(oldest);

        received + self.pending.release(messages)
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
            pending: Pending::default(),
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

    /// Whether the state is also in a database.
    pub fn durable(&self) -> bool {
        self.0.is_some()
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

    /// Reads the tasks of a job that left the memory, or nothing when they are gone.
    pub async fn recall(&self, cluster: &str, wanted: Wanted, patience: Duration) -> Result<Option<SavedTasks>, Denied> {
        let Some(queue) = &self.0 else {
            return Ok(None);
        };

        let (done, wait) = oneshot::channel();
        let _ = queue.send.send(Message::Recall(cluster.to_string(), wanted, done));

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
    async fn a_job_with_many_files_is_deleted_in_pages_that_hold_nobody_back() {
        let (journal, mut inbox) = Journal::open();
        let mut messages = Vec::new();

        assert_eq!(Change::drop_job("one", "job", 0, 0).len(), 1);
        assert_eq!(Change::drop_job("one", "job", 200, PAGE_BYTES).len(), 1);
        assert_eq!(Change::drop_job("one", "job", 1, 4 * PAGE_BYTES).len(), 1);
        assert_eq!(Change::drop_job("one", "job", 600, 0).len(), 4);

        for change in Change::drop_job("large", "job", 300, 3 * PAGE_BYTES) {
            journal.record(|| change);
        }

        journal.record(|| file("small", 1));

        assert!(journal.backlog().bytes < PAGE_BYTES);
        assert_eq!(inbox.receive(&mut messages, 10, PAGE_BYTES).await, 1);
        assert_eq!(inbox.receive(&mut messages, 10, PAGE_BYTES).await, 2);

        messages.remove(0);

        assert_eq!(taken(&mut messages), ["small 1", "all"]);
        assert_eq!(inbox.receive(&mut messages, 10, PAGE_BYTES).await, 1);
        assert_eq!(inbox.receive(&mut messages, 10, PAGE_BYTES).await, 1);
        assert_eq!(journal.backlog().changes, 1);
        assert!(matches!(&messages[1], Message::Change { change, .. } if matches!(**change, Change::DropJob { bytes: 0, .. })));
    }

    fn file(cluster: &str, task: u64) -> Change {
        Change::File {
            cluster: cluster.into(),
            task,
            direction: "in",
            name: "file".into(),
            bytes: vec![0; 1000].into(),
        }
    }

    fn taken(messages: &mut Vec<Message>) -> Vec<String> {
        messages
            .drain(..)
            .map(|message| match message {
                Message::Change { change, .. } => match *change {
                    Change::File { cluster, task, .. } => format!("{cluster} {task}"),
                    _ => "all".into(),
                },
                Message::Flush(..) => "flush".into(),
                Message::Check(_) => "check".into(),
                Message::Read(..) | Message::Recall(..) => "read".into(),
            })
            .collect()
    }

    #[tokio::test]
    async fn the_files_of_one_cluster_do_not_hold_back_another() {
        let (journal, mut inbox) = Journal::open();
        let mut messages = Vec::new();

        scoped(async {
            journal.record(|| file("large", 1));
            journal.record(|| file("large", 2));
            journal.record(|| file("large", 3));
        })
        .await;

        let small = journal.clone();
        let saved = tokio::spawn(scoped(async move {
            small.record(|| file("small", 1));
            small.saved().await
        }));

        tokio::task::yield_now().await;

        assert_eq!(inbox.receive(&mut messages, 2, u64::MAX).await, 3);
        assert_eq!(taken(&mut messages), ["large 1", "small 1", "flush"]);
        assert_eq!(inbox.receive(&mut messages, 10, u64::MAX).await, 2);
        assert_eq!(taken(&mut messages), ["large 2", "large 3"]);

        drop(journal);

        assert_eq!(inbox.receive(&mut messages, 10, u64::MAX).await, 0);
        assert!(saved.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn a_change_for_all_clusters_keeps_its_place() {
        let (journal, mut inbox) = Journal::open();
        let mut messages = Vec::new();

        journal.record(|| file("one", 1));
        journal.record(|| file("one", 2));
        journal.record(|| Change::ForgetSessions { before: 0 });
        journal.record(|| file("two", 1));

        let (done, _wait) = oneshot::channel();
        let _ = journal.0.as_ref().unwrap().send.send(Message::Flush(done, None));

        assert_eq!(inbox.receive(&mut messages, 3, u64::MAX).await, 3);
        assert_eq!(taken(&mut messages), ["one 1", "one 2", "all"]);
        assert_eq!(inbox.receive(&mut messages, 3, u64::MAX).await, 2);
        assert_eq!(taken(&mut messages), ["two 1", "flush"]);
    }

    #[tokio::test]
    async fn a_state_in_memory_always_has_room() {
        let journal = Journal::default();

        journal.record(|| module(1000));

        assert_eq!(journal.room(0, PATIENCE).await, Ok(()));
        assert!(journal.answers(PATIENCE).await);
    }
}
