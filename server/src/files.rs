use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use sha2::{Digest, Sha256};
use synapse_core::limits::{refused, Denied, Refused, Reservation};
use synapse_protocol::project::{pack, unpack, Digests, Missing, Project, ProjectResponse, BATCH_BYTES, MAX_PROJECT_FILES};
use tokio::sync::oneshot;
use tokio::time::{sleep, timeout, Instant};

use crate::auth::{read_timeout, Caller};
use crate::digest::{digest, digesting};
use crate::App;

const BAD_FILES: Denied = (StatusCode::BAD_REQUEST, "not a valid list of files");
const TOO_MANY: Denied = (StatusCode::PAYLOAD_TOO_LARGE, "too many files in one request");
const NO_FILE: Denied = (StatusCode::NOT_FOUND, "no such file in this project");
const BUSY: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many downloads in progress, try again");
const PATIENCE: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(50);

/// Files copied for one answer.
struct Packed {
    bytes: Vec<u8>,
    _sending: oneshot::Sender<()>,
}

impl AsRef<[u8]> for Packed {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

/// Waits for room to copy files. One answer always fits, whatever its size.
async fn room(app: &App, caller: &Caller, size: u64) -> Result<Reservation, Denied> {
    let deadline = Instant::now() + PATIENCE;
    let size = size.min(app.limits.upload_bytes);

    loop {
        if let Ok(room) = app.downloads.reserve(&app.limits, &caller.cluster, caller.address, size) {
            return Ok(room);
        }

        if Instant::now() >= deadline {
            return Err(BUSY);
        }

        sleep(PAUSE).await;
    }
}

/// Keeps the room until the answer was sent, or for as long as a slow client may take.
fn lend(room: Reservation, size: u64) -> oneshot::Sender<()> {
    let (sending, sent) = oneshot::channel();

    tokio::spawn(async move {
        let _ = timeout(read_timeout(size), sent).await;

        drop(room);
    });

    sending
}

pub async fn missing(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Json(digests): Json<Digests>,
) -> Result<Json<Missing>, Denied> {
    if digests.shas.len() > MAX_PROJECT_FILES {
        return Err(TOO_MANY);
    }

    let missing = app.lock().missing_files(&caller.cluster, digests.shas);

    app.journal.saved().await?;

    Ok(Json(Missing { missing }))
}

pub async fn put_files(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<Digests>, Denied> {
    let packed = body.clone();

    let files = digesting(&body, move || {
        let files = unpack(&packed).map_err(|_| BAD_FILES)?;

        if files.len() > MAX_PROJECT_FILES {
            return Err(TOO_MANY);
        }

        Ok(files.into_iter().map(|file| (hex::encode(Sha256::digest(file)), Bytes::copy_from_slice(file))).collect::<Vec<_>>())
    })
    .await??;

    let shas = files.iter().map(|(sha, _)| sha.clone()).collect();

    app.lock().put_files(&caller.cluster, files)?;
    app.journal.saved().await?;

    Ok(Json(Digests { shas }))
}

pub async fn put_project(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<ProjectResponse>, Refused> {
    let bad = |reason: String| (StatusCode::UNPROCESSABLE_ENTITY, reason);

    let project: Project = serde_json::from_slice(&body).map_err(|error| bad(format!("not a valid project: {error}")))?;

    project.check().map_err(|error| bad(error.to_string()))?;

    let sha = digest(&body).await.map_err(refused)?;

    app.lock().put_project(&caller.cluster, &sha, body, &project).map_err(refused)?;
    app.journal.saved().await.map_err(refused)?;

    Ok(Json(ProjectResponse { project: sha }))
}

pub async fn read_files(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(project): Path<String>,
    Json(digests): Json<Digests>,
) -> Result<Bytes, Denied> {
    if digests.shas.len() > MAX_PROJECT_FILES {
        return Err(TOO_MANY);
    }

    let files = {
        let store = app.lock();
        let cluster = store.get(&caller.cluster).ok_or(NO_FILE)?;

        cluster.project_files(&project, caller.key.as_deref(), &digests.shas).ok_or(NO_FILE)?
    };

    let size: u64 = files.iter().map(|file| file.len() as u64).sum();

    if files.len() > 1 && size > app.limits.upload_bytes.max(BATCH_BYTES) {
        return Err(TOO_MANY);
    }

    let room = room(&app, &caller, size).await?;

    Ok(Bytes::from_owner(Packed {
        bytes: pack(&files),
        _sending: lend(room, size),
    }))
}

#[cfg(test)]
mod tests {
    use synapse_core::limits::{Limits, Uploads};

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_room_of_an_answer_is_free_once_it_was_sent() {
        let limits = Limits {
            upload_bytes: 10,
            inflight_bytes: 20,
            ..Limits::default()
        };
        let downloads = Uploads::default();
        let reserve = || downloads.reserve(&limits, "cluster", None, 10);

        let answer = Bytes::from_owner(Packed {
            bytes: b"0123456789".to_vec(),
            _sending: lend(reserve().unwrap(), 10),
        });
        let part = answer.slice(2..4);

        drop(answer);
        sleep(PAUSE).await;

        assert_eq!(&part[..], b"23");
        assert!(reserve().is_err());

        drop(part);
        sleep(PAUSE).await;

        assert!(reserve().is_ok());

        let _late = lend(reserve().unwrap(), 10);

        sleep(PAUSE).await;

        assert!(reserve().is_err());

        sleep(read_timeout(10)).await;

        assert!(reserve().is_ok());
    }
}
