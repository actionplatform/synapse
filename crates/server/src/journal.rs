use std::time::SystemTime;

use axum::body::Bytes;
use axum::http::StatusCode;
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

pub enum Message {
    Change(Box<Change>),
    Flush(oneshot::Sender<bool>),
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
            let _ = send.send(Message::Change(Box::new(change())));
        }
    }

    /// Waits until every change recorded so far is in the database.
    pub async fn saved(&self) -> Result<(), Denied> {
        let Some(send) = &self.0 else {
            return Ok(());
        };

        let (done, wait) = oneshot::channel();
        let _ = send.send(Message::Flush(done));

        match wait.await {
            Ok(true) => Ok(()),
            _ => Err(NOT_SAVED),
        }
    }
}
