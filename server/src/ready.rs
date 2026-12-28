use std::sync::TryLockError;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use tokio::sync::Mutex;
use tokio::time::{sleep, Instant};

use crate::{App, Shared};

/// Longer than one check of the database.
const PATIENCE: Duration = Duration::from_secs(4);
/// How long an answer is given again, so that many callers cost one check.
const FRESH: Duration = Duration::from_secs(1);
const PAUSE: Duration = Duration::from_millis(10);

type Verdict = Result<(), &'static str>;

/// The last check of the server.
#[derive(Default)]
pub struct Readiness(Mutex<Option<(Instant, Verdict)>>);

impl Shared {
    fn locked(&self) -> bool {
        matches!(self.store.try_lock(), Err(TryLockError::WouldBlock))
    }

    async fn unlocked(&self) -> bool {
        let deadline = Instant::now() + PATIENCE;

        while self.locked() {
            if Instant::now() >= deadline {
                return false;
            }

            sleep(PAUSE).await;
        }

        true
    }

    async fn verdict(&self) -> Verdict {
        let (unlocked, saves) = tokio::join!(self.unlocked(), self.journal.answers(PATIENCE));

        if !unlocked {
            return Err("the state is locked");
        }

        if !saves {
            return Err("the database does not answer");
        }

        Ok(())
    }
}

/// Whether the server can do its work now, which `GET /` does not tell.
pub async fn read(State(app): State<App>) -> (StatusCode, Json<serde_json::Value>) {
    let verdict = {
        let mut last = app.readiness.0.lock().await;

        match *last {
            Some((at, verdict)) if at.elapsed() < FRESH => verdict,
            _ => {
                let verdict = app.verdict().await;

                *last = Some((Instant::now(), verdict));

                verdict
            }
        }
    };

    let verdict = if app.stopping() { Err("the server stops") } else { verdict };

    match verdict {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ready": true }))),
        Err(reason) => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({ "ready": false, "reason": reason }))),
    }
}
