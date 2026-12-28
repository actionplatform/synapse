use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use synapse_protocol::{NewTask, TaskEvent, LEASE_SECS};
use tokio::sync::Notify;

use super::history;
use super::live::LiveLog;
use super::LOG_NAME;
use crate::accounts::cost;
use crate::artifacts::Content;
use crate::nodes::QUORUM;
use crate::state::{idle, millis, Weighed, ITEM_BYTES};

pub(crate) const MODULE_RETRIES: u32 = 2;
pub(crate) const MAX_LOSSES: u32 = 3;
const MAX_DELAY: Duration = Duration::from_secs(60);
const TEXT_BYTES: u64 = 64;
const MAX_EVENTS: usize = 32;
const MAX_DETAIL: usize = 256;
const UNDELIVERED: &str = "the task did not reach the node";

pub(crate) const LEASED: usize = 0;
pub(crate) const WAITING: usize = 1;
pub(crate) const DISPUTED: usize = 2;

/// The group of the tasks that ended in quarantine, next to those of the open states.
pub(crate) const SET_ASIDE: usize = 3;

/// When a task may need the attention of the server.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Moment {
    Expires(Instant),
    Changed(SystemTime),
}

/// A number from 0 to 1 that nobody can predict.
pub(crate) fn chance() -> f64 {
    f64::from(OsRng.next_u32()) / f64::from(u32::MAX)
}

/// Doubles the delay on each failure, then takes a random part of its second half.
pub(crate) fn backoff(delay: Duration, failures: u32) -> Duration {
    let full = delay.saturating_mul(1 << failures.saturating_sub(1).min(16)).min(MAX_DELAY);

    full.mul_f64(0.5 + chance() / 2.0)
}

/// The digest of the result of one node.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Vote {
    pub(crate) node: String,
    pub(crate) digest: String,
}

pub enum Status {
    Staging,
    Pending,
    Leased { agent: String, attempt: u64, expires: Instant },
    Done,
    Failed,
}

impl Status {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Staging => "staging",
            Self::Pending => "pending",
            Self::Leased { .. } => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    pub(crate) fn bucket(&self) -> usize {
        match self {
            Self::Staging => history::STAGING,
            Self::Pending => history::PENDING,
            Self::Leased { .. } => history::RUNNING,
            Self::Done => history::DONE,
            Self::Failed => history::FAILED,
        }
    }
}

/// The memory a specification takes. Each text of its lists costs more than the bytes the client sent.
pub(crate) fn spec_size(spec: &NewTask, sent: u64) -> u64 {
    let texts = spec.args.len()
        + spec.input_names.len()
        + spec.runs_on.len()
        + spec.avoid.len()
        + spec.tolerates.len()
        + spec.artifacts.len()
        + 2 * spec.env.len();

    sent + TEXT_BYTES * texts as u64
}

/// A digest of what a specification asks of a node.
fn needs(spec: &NewTask) -> [u8; 32] {
    let command = (spec.command.is_some(), spec.image.is_some(), spec.features());
    let labels = (&spec.runs_on, &spec.avoid, &spec.tolerates, &spec.requires);
    let rest = (spec.limits.memory_mb, spec.cpu_millis, spec.disk_mb, &spec.application);

    Sha256::digest(serde_json::to_vec(&(command, labels, rest)).unwrap_or_default()).into()
}

/// A number for a job. Two jobs with the same number take their turns as one.
fn group(job: &str) -> u64 {
    let mut hasher = DefaultHasher::new();

    job.hash(&mut hasher);
    hasher.finish()
}

/// What the tasks that are looked at together share. Those that ask for the same are next to each other.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Kind {
    pub(crate) needs: [u8; 32],
    job: u64,
}

/// The attempts a task gets when it is sent, and again each time it is released.
pub(crate) fn budget(spec: &NewTask) -> u32 {
    1 + spec.retries.unwrap_or(if spec.command.is_some() { 0 } else { MODULE_RETRIES })
}

pub struct Task {
    pub spec: NewTask,
    pub inputs: HashMap<String, Content>,
    pub outputs: HashMap<String, Content>,
    pub live: LiveLog,
    pub status: Status,
    pub attempts: u32,
    pub agent: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub outcome: Option<String>,
    pub(crate) max_attempts: u32,
    pub(crate) losses: u32,
    pub(crate) retry_at: Option<SystemTime>,
    pub(crate) quarantined: bool,
    pub(crate) votes: Vec<Vote>,
    /// Wakes the readers of the log.
    pub(crate) wake: Arc<Notify>,
    kind: Kind,
    digests: BTreeMap<String, String>,
    spec_bytes: u64,
    pub(crate) changed: SystemTime,
    pub(crate) started: Option<SystemTime>,
    pub(crate) counted: Option<usize>,
    pub(crate) events: Vec<TaskEvent>,
    /// The number of the first of `events`.
    pub(crate) first_event: u64,
    /// The number of the first event that was not sent to the database.
    pub(crate) saved_events: u64,
    pub(crate) leased: Option<Instant>,
    /// Whether the node said something about the attempt in progress.
    heard: bool,
    /// The digest of the last completion that was taken.
    pub(crate) settled: Option<[u8; 32]>,
    /// CPU time of the attempts that ended and were not charged yet.
    pub(crate) spent_ms: u64,
}

impl Task {
    /// Whether this attempt of this agent is the one that counts now.
    pub fn leased(&self, agent_id: &str, attempt_id: u64) -> bool {
        matches!(&self.status, Status::Leased { agent, attempt, .. } if agent == agent_id && *attempt == attempt_id)
    }

    pub(crate) fn new(spec: NewTask, sent: u64) -> Self {
        Self {
            spec_bytes: spec_size(&spec, sent),
            max_attempts: budget(&spec),
            losses: 0,
            retry_at: None,
            quarantined: false,
            votes: Vec::new(),
            wake: Arc::default(),
            kind: Kind {
                needs: needs(&spec),
                job: group(&spec.job_id),
            },
            digests: BTreeMap::new(),
            spec,
            inputs: HashMap::new(),
            outputs: HashMap::new(),
            live: LiveLog::default(),
            status: Status::Staging,
            attempts: 0,
            agent: None,
            elapsed_ms: None,
            outcome: None,
            changed: SystemTime::now(),
            started: None,
            counted: None,
            events: Vec::new(),
            first_event: 0,
            saved_events: 0,
            leased: None,
            heard: false,
            settled: None,
            spent_ms: 0,
        }
    }

    /// Keeps the machine of the attempt in progress and the time it ran, which an end without a result would lose.
    pub(crate) fn keep_attempt(&mut self) {
        if !matches!(self.status, Status::Leased { .. }) {
            return;
        }

        let Some(start) = self.events.iter().rev().find(|event| event.kind == "started") else {
            return;
        };

        self.elapsed_ms = Some(millis(SystemTime::now()).saturating_sub(start.at_ms));
        self.agent = start.node.clone();
    }

    /// Adds an event. It belongs to the node of the attempt in progress, if there is one.
    pub fn log(&mut self, kind: &str, detail: Option<&str>) {
        let node = self.events.last().filter(|event| event.kind == "started").and_then(|event| event.node.clone());

        self.push_event(kind, node, detail);
    }

    pub(crate) fn push_event(&mut self, kind: &str, node: Option<String>, detail: Option<&str>) {
        self.forget_events(MAX_EVENTS - 1);
        self.events.push(TaskEvent {
            at_ms: millis(SystemTime::now()),
            kind: kind.into(),
            node,
            detail: detail.map(|detail| detail.chars().take(MAX_DETAIL).collect()),
        });
    }

    fn forget_events(&mut self, keep: usize) {
        let extra = self.events.len().saturating_sub(keep);

        self.events.drain(..extra);
        self.first_event += extra as u64;
    }

    /// The number that the next event takes.
    pub(crate) fn next_event(&self) -> u64 {
        self.first_event + self.events.len() as u64
    }

    /// Puts back the event with this number. Events come in the order of their numbers.
    pub(crate) fn restore_event(&mut self, number: u64, event: TaskEvent) {
        if number > self.next_event() {
            self.events.clear();
            self.first_event = number;
        }

        let Some(at) = number.checked_sub(self.first_event).map(|at| at as usize) else {
            return;
        };

        match self.events.get_mut(at) {
            Some(held) => *held = event,
            None => self.events.push(event),
        }

        self.forget_events(MAX_EVENTS);
        self.saved_events = self.next_event();
    }

    /// The events that a new task starts with. Later ones are saved one by one.
    pub(crate) fn events_json(&self) -> String {
        match self.first_event {
            0 => serde_json::to_string(&self.events).unwrap_or_else(|_| "[]".into()),
            _ => "[]".into(),
        }
    }

    pub fn finished(&self) -> bool {
        matches!(self.status, Status::Done | Status::Failed)
    }

    pub fn failed(&self) -> bool {
        matches!(self.status, Status::Failed)
    }

    /// CPU time of the attempt in progress.
    pub(crate) fn spending_ms(&self) -> u64 {
        self.leased.map_or(0, |since| cost(since, self.spec.cpu_millis))
    }

    pub fn set(&mut self, status: Status) {
        self.spent_ms += self.spending_ms();
        self.leased = matches!(status, Status::Leased { .. }).then(Instant::now);
        self.heard = false;
        self.status = status;
        self.changed = SystemTime::now();

        if self.finished() && !self.quarantined {
            self.inputs = HashMap::new();
        }

        self.wake.notify_waiters();
    }

    pub(crate) fn hear(&mut self) {
        self.heard = true;
    }

    /// How long the attempt in progress runs without a word of its node.
    pub(crate) fn unheard(&self) -> Option<Duration> {
        self.leased.filter(|_| !self.heard).map(|since| since.elapsed())
    }

    /// Goes on with the attempt that ran when the server stopped. It counts as heard, because its node may have started it.
    pub(crate) fn resume(&mut self, agent: String) {
        self.status = Status::Leased {
            agent,
            attempt: u64::from(self.attempts),
            expires: Instant::now() + Duration::from_secs(LEASE_SECS),
        };
        self.leased = Some(Instant::now());
        self.heard = true;
    }

    pub(crate) fn requeue(&mut self, wait: Duration) {
        self.outputs = HashMap::new();
        self.digests = BTreeMap::new();
        self.live = LiveLog::default();
        self.retry_at = (!wait.is_zero()).then(|| SystemTime::now() + wait);
        self.set(Status::Pending);
    }

    pub(crate) fn last_attempt(&self) -> bool {
        self.attempts >= self.max_attempts
    }

    /// Ends an attempt without a result. The task waits for the next one, or is set aside after the last.
    pub fn fail(&mut self, delay: Duration) {
        if self.last_attempt() {
            self.quarantined = self.spec.command.is_none() || budget(&self.spec) > 1;
            self.set(Status::Failed);

            return;
        }

        let failures = (self.attempts + budget(&self.spec)).saturating_sub(self.max_attempts);

        self.requeue(backoff(delay, failures));
    }

    /// Ends an attempt whose node is gone. It does not count as one of the attempts, but a task that lost too many nodes
    /// is set aside, because it may be what takes them down.
    pub(crate) fn lose(&mut self, reason: &str, delay: Duration) {
        self.losses += 1;
        self.max_attempts += 1;
        self.log("lost", Some(reason));

        if self.losses < MAX_LOSSES.max(budget(&self.spec)) {
            self.outcome = Some(reason.into());
            self.requeue(backoff(delay, self.losses));

            return;
        }

        self.outcome = Some(format!("{reason}; set aside after {} lost nodes", self.losses));
        self.quarantined = true;
        self.set(Status::Failed);
    }

    /// Ends an attempt that never reached its node. It counts neither as an attempt nor as a lost node.
    pub(crate) fn give_back(&mut self) {
        self.max_attempts += 1;
        self.log("returned", Some(UNDELIVERED));
        self.outcome = Some(UNDELIVERED.into());
        self.requeue(Duration::ZERO);
    }

    /// Keeps an output. Its digest is kept when something will compare or pass on the file.
    pub fn keep(&mut self, name: String, content: impl Into<Content>, digest: Option<String>) {
        if let Some(digest) = digest {
            self.digests.insert(name.clone(), digest);
        }

        self.outputs.insert(name, content.into());
    }

    /// Forgets what a finished task returned, except its log. Answers the bytes it held, or nothing when there was no file.
    pub(crate) fn drop_outputs(&mut self) -> Option<u64> {
        let returned = |name: &String| name != LOG_NAME;

        if !self.outputs.keys().any(returned) {
            return None;
        }

        let bytes = self.outputs.iter().filter(|(name, _)| returned(name)).map(|(_, content)| content.size()).sum();

        self.outputs.retain(|name, _| !returned(name));

        Some(bytes)
    }

    /// The number of its files and the bytes they hold.
    pub(crate) fn files(&self) -> (u64, u64) {
        let sizes = self.inputs.values().chain(self.outputs.values()).map(Content::size);

        sizes.fold((0, 0), |(files, bytes), size| (files + 1, bytes + size))
    }

    pub(crate) fn digest_of(&self, name: &str) -> Option<&String> {
        self.digests.get(name)
    }

    pub(crate) fn digest(&self) -> String {
        let mut all = Sha256::new();

        for (name, digest) in &self.digests {
            all.update((name.len() as u64).to_be_bytes());
            all.update(name);
            all.update(digest);
        }

        hex::encode(all.finalize())
    }

    pub(crate) fn voted(&self, node: &str) -> bool {
        self.votes.iter().any(|vote| vote.node == node)
    }

    pub(crate) fn waiting(&self) -> Option<Duration> {
        self.retry_at?.duration_since(SystemTime::now()).ok()
    }

    /// How long the task has been ready for a node.
    pub(crate) fn waited(&self) -> Duration {
        idle(self.retry_at.unwrap_or(self.changed))
    }

    pub(crate) fn claimable(&self) -> bool {
        matches!(self.status, Status::Pending) && self.waiting().is_none()
    }
}

impl Weighed for Task {
    type Moment = Moment;
    type Kind = Kind;

    fn weight(&self) -> u64 {
        let files: u64 = self.inputs.iter().chain(&self.outputs).map(|(name, content)| file_size(name, content.size())).sum();

        let events: u64 = self
            .events
            .iter()
            .map(|event| {
                let texts = event.node.as_ref().map_or(0, String::len) + event.detail.as_ref().map_or(0, String::len);

                TEXT_BYTES + texts as u64
            })
            .sum();

        ITEM_BYTES
            + self.spec_bytes
            + files
            + events
            + self.live.len() as u64
            + self.outcome.as_ref().map_or(0, |outcome| outcome.len() as u64)
    }

    fn group(&self) -> Option<usize> {
        if self.finished() {
            return self.quarantined.then_some(SET_ASIDE);
        }

        Some(self.status.bucket())
    }

    fn aging(&self) -> Option<(usize, Moment)> {
        match self.status {
            Status::Leased { expires, .. } => Some((LEASED, Moment::Expires(expires))),
            Status::Pending if self.votes.len() >= QUORUM => Some((DISPUTED, Moment::Changed(self.changed))),
            Status::Staging | Status::Pending => Some((WAITING, Moment::Changed(self.changed))),
            Status::Done | Status::Failed => None,
        }
    }

    fn kind(&self) -> Option<Kind> {
        matches!(self.status, Status::Pending).then_some(self.kind)
    }
}

pub fn file_size(name: &str, bytes: u64) -> u64 {
    ITEM_BYTES + name.len() as u64 + bytes
}
