use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use sha2::{Digest, Sha256};
use synapse_core::limits::{refused, Denied, Refused};
use synapse_protocol::project::{pack, unpack, Digests, Missing, Project, ProjectResponse, BATCH_BYTES, MAX_PROJECT_FILES};

use crate::auth::Caller;
use crate::digest::{digest, digesting};
use crate::App;

const BAD_FILES: Denied = (StatusCode::BAD_REQUEST, "not a valid list of files");
const TOO_MANY: Denied = (StatusCode::PAYLOAD_TOO_LARGE, "too many files in one request");
const NO_FILE: Denied = (StatusCode::NOT_FOUND, "no such file in this project");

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
) -> Result<Vec<u8>, Denied> {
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

    Ok(pack(&files))
}
