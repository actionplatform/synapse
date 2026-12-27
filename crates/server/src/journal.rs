use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use axum::body::Bytes;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use tokio::sync::{mpsc, oneshot};

use crate::limits::Denied;

const NOT_SAVED: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "the state could not be saved");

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
    },
    File {
        cluster: String,
        task: u64,
        direction: &'static str,
        name: String,
        bytes: Bytes,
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

impl Change {
    pub fn parts(&self) -> &[Change] {
        match self {
            Self::Together(changes) => changes,
            change => std::slice::from_ref(change),
        }
    }
}

/// The request a change comes from, or nothing for the work of the server itself.
pub type Origin = Option<u64>;

pub enum Message {
    Change(Box<Change>, Origin),
    Flush(oneshot::Sender<bool>, Origin),
}

static REQUESTS: AtomicU64 = AtomicU64::new(0);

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

pub async fn track(request: Request, next: Next) -> Response {
    scoped(next.run(request)).await
}

/// Sends every change of the state to the database writer, in order. Does nothing when the state lives in memory.
#[derive(Clone, Default)]
pub struct Journal(Option<mpsc::UnboundedSender<Message>>);

impl Journal {
    pub fn open() -> (Self, mpsc::UnboundedReceiver<Message>) {
        let (send, receive) = mpsc::unbounded_channel();

        (Self(Some(send)), receive)
    }

    pub fn record(&self, change: impl FnOnce() -> Change) {
        if let Some(send) = &self.0 {
            let _ = send.send(Message::Change(Box::new(change()), origin()));
        }
    }

    /// Waits until every change recorded so far is written. It fails when the database refused one of this request.
    pub async fn saved(&self) -> Result<(), Denied> {
        let Some(send) = &self.0 else {
            return Ok(());
        };

        let (done, wait) = oneshot::channel();
        let _ = send.send(Message::Flush(done, origin()));

        match wait.await {
            Ok(true) => Ok(()),
            _ => Err(NOT_SAVED),
        }
    }
}
