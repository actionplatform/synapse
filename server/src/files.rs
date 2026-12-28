use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Extension, Path, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use bytes::{BufMut, BytesMut};
use futures_util::stream;
use sha2::{Digest, Sha256};
use synapse_core::artifacts::{Content, Place};
use synapse_core::limits::{refused, Denied, Refused, Reservation};
use synapse_protocol::identity;
use synapse_protocol::project::{unpack, Digests, Missing, Project, ProjectResponse, BATCH_BYTES, MAX_PROJECT_FILES};
use tokio::sync::oneshot;
use tokio::time::{sleep, timeout, Instant};

use crate::auth::{read_timeout, Caller};
use crate::digest::digesting;
use crate::App;

const BAD_FILES: Denied = (StatusCode::BAD_REQUEST, "not a valid list of files");
const TOO_MANY: Denied = (StatusCode::PAYLOAD_TOO_LARGE, "too many files in one request");
const NO_FILE: Denied = (StatusCode::NOT_FOUND, "no such file in this project");
const BUSY: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many downloads in progress, try again");
const PATIENCE: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(50);

/// Smaller files travel together, larger ones as the server holds them.
const PIECE_BYTES: usize = 64 << 10;

/// Bytes of an answer, which keep its room until they were sent.
struct Piece {
    bytes: Bytes,
    _sending: Arc<oneshot::Sender<()>>,
}

impl AsRef<[u8]> for Piece {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

/// The pieces of the body that `synapse_protocol::project::pack` makes, joined only when they are asked for.
pub struct Packing {
    files: std::vec::IntoIter<Bytes>,
    large: Option<Bytes>,
    sending: Arc<oneshot::Sender<()>>,
}

impl Packing {
    fn new(files: Vec<Bytes>, sending: oneshot::Sender<()>) -> Self {
        Self {
            files: files.into_iter(),
            large: None,
            sending: Arc::new(sending),
        }
    }

    fn join(&mut self) -> Option<Bytes> {
        let mut joined = BytesMut::new();

        while joined.len() < PIECE_BYTES {
            let Some(file) = self.files.next() else {
                break;
            };

            joined.put_u64(file.len() as u64);

            if file.len() >= PIECE_BYTES {
                self.large = Some(file);

                break;
            }

            joined.extend_from_slice(&file);
        }

        (!joined.is_empty()).then(|| joined.freeze())
    }
}

impl Iterator for Packing {
    type Item = Bytes;

    fn next(&mut self) -> Option<Bytes> {
        let bytes = self.large.take().or_else(|| self.join())?;

        Some(Bytes::from_owner(Piece {
            bytes,
            _sending: self.sending.clone(),
        }))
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

/// Reads a file from the database, unless another request brought it back to memory in the meantime.
async fn saved(app: &App, place: Place) -> Result<Option<Bytes>, Denied> {
    if let Place::Module { cluster, sha } = &place {
        let kept = app.cluster(cluster).lock().get(cluster).and_then(|cluster| cluster.module(sha, None));

        if let Some(Content::Here(bytes)) = kept {
            return Ok(Some(bytes));
        }
    }

    let found = app.journal.read(place.clone(), PATIENCE).await?;

    if let (Place::Module { cluster, sha }, Some(bytes)) = (&place, &found) {
        if let Some(cluster) = app.cluster(cluster).lock().get_mut(cluster) {
            cluster.warm(sha, bytes);
        }
    }

    Ok(found)
}

/// The bytes of a file, or nothing when it is gone. Those that only the database held take room until they were sent.
pub async fn read(app: &App, caller: &Caller, content: Content, place: Place) -> Result<Option<Bytes>, Denied> {
    let size = match content {
        Content::Here(bytes) => return Ok(Some(bytes)),
        Content::Saved(size) => size,
    };
    let room = room(app, caller, size).await?;

    let Some(bytes) = saved(app, place).await? else {
        return Ok(None);
    };

    Ok(Some(Bytes::from_owner(Piece {
        bytes,
        _sending: Arc::new(lend(room, size)),
    })))
}

pub async fn missing(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Json(digests): Json<Digests>,
) -> Result<Json<Missing>, Denied> {
    if digests.shas.len() > MAX_PROJECT_FILES {
        return Err(TOO_MANY);
    }

    let missing = app.cluster(&caller.cluster).lock().missing_files(&caller.cluster, digests.shas);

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

    app.cluster(&caller.cluster).lock().put_files(&caller.cluster, files)?;
    app.journal.saved().await?;

    Ok(Json(Digests { shas }))
}

pub async fn put_project(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<ProjectResponse>, Refused> {
    let bad = |reason: String| (StatusCode::UNPROCESSABLE_ENTITY, reason);
    let text = body.clone();

    let (project, sha) = digesting(&body, move || {
        let project: Project = serde_json::from_slice(&text).map_err(|error| bad(format!("not a valid project: {error}")))?;

        project.check().map_err(|error| bad(error.to_string()))?;

        Ok((project, identity::digest(&text)))
    })
    .await
    .map_err(refused)??;

    app.cluster(&caller.cluster).lock().put_project(&caller.cluster, &sha, body, &project).map_err(refused)?;
    app.journal.saved().await.map_err(refused)?;

    Ok(Json(ProjectResponse { project: sha }))
}

/// The size of the packed files that a caller asks for, and their pieces.
pub async fn packed(app: &App, caller: &Caller, project: &str, digests: &Digests) -> Result<(u64, Packing), Denied> {
    if digests.shas.len() > MAX_PROJECT_FILES {
        return Err(TOO_MANY);
    }

    let contents = {
        let slot = app.cluster(&caller.cluster);
        let store = slot.lock();
        let cluster = store.get(&caller.cluster).ok_or(NO_FILE)?;

        cluster.project_files(project, caller.key.as_deref(), &digests.shas).ok_or(NO_FILE)?
    };

    let size: u64 = contents.iter().map(Content::size).sum();

    if contents.len() > 1 && size > app.limits.upload_bytes.max(BATCH_BYTES) {
        return Err(TOO_MANY);
    }

    let room = room(app, caller, size).await?;
    let mut files = Vec::with_capacity(contents.len());

    for (content, sha) in contents.into_iter().zip(&digests.shas) {
        let place = || Place::Module {
            cluster: caller.cluster.clone(),
            sha: sha.clone(),
        };

        files.push(match content {
            Content::Here(bytes) => bytes,
            Content::Saved(_) => saved(app, place()).await?.ok_or(NO_FILE)?,
        });
    }

    let length = size + (size_of::<u64>() * files.len()) as u64;

    Ok((length, Packing::new(files, lend(room, size))))
}

pub async fn read_files(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(project): Path<String>,
    Json(digests): Json<Digests>,
) -> Result<impl IntoResponse, Denied> {
    let (length, packing) = packed(&app, &caller, &project, &digests).await?;

    let headers = [(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_LENGTH, length.to_string())];

    Ok((headers, Body::from_stream(stream::iter(packing.map(Ok::<_, Infallible>)))))
}

#[cfg(test)]
mod tests {
    use synapse_core::limits::{Limits, Uploads};
    use synapse_protocol::project::pack;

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

        let files = vec![Bytes::from_static(b"01234"), Bytes::from_static(b"56789")];
        let mut packing = Packing::new(files, lend(reserve().unwrap(), 10));
        let part = packing.next().unwrap().slice(8..10);

        assert!(packing.next().is_none());

        drop(packing);
        sleep(PAUSE).await;

        assert_eq!(&part[..], b"01");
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

    #[tokio::test]
    async fn the_pieces_of_an_answer_are_the_packed_files_and_a_large_file_is_not_copied() {
        let sizes = [0, 5, PIECE_BYTES - 1, PIECE_BYTES, 3, 3 * PIECE_BYTES, 1];
        let files: Vec<Bytes> = sizes.iter().map(|size| Bytes::from(vec![7; *size])).collect();
        let pieces: Vec<Bytes> = Packing::new(files.clone(), oneshot::channel().0).collect();

        assert_eq!(pieces.concat(), pack(&files));
        assert!([3, 5].iter().all(|large| pieces.iter().any(|piece| piece.as_ptr() == files[*large].as_ptr())));
    }
}
