use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::de::DeserializeOwned;
use synapse_core::limits::{refused, Denied, Refused};
use synapse_protocol::application::{ApplicationInfo, CreatedApplication};

use crate::auth::Caller;
use crate::App;

fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T, Refused> {
    serde_json::from_slice(body).map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))
}

pub async fn create(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<CreatedApplication>, Refused> {
    let created = app.lock().create_application(&caller.cluster, read(&body)?)?;

    app.journal.saved().await.map_err(refused)?;

    Ok(Json(created))
}

pub async fn list(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<Vec<ApplicationInfo>> {
    let store = app.lock();

    Json(store.get(&caller.cluster).map(|cluster| cluster.describe_applications()).unwrap_or_default())
}

pub async fn set_rules(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    body: Bytes,
) -> Result<Json<ApplicationInfo>, Refused> {
    let application = app.lock().set_rules(&caller.cluster, &name, read(&body)?)?;

    app.journal.saved().await.map_err(refused)?;

    Ok(Json(application))
}

pub async fn revoke(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<StatusCode, Denied> {
    app.lock().revoke_application(&caller.cluster, &name)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}
