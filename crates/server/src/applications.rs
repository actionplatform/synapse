use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use synapse_protocol::application::{valid_name, ApplicationInfo, CreatedApplication, NewApplication, Rules};
use synapse_protocol::cluster;

use crate::auth::{digest, Caller};
use crate::limits::{refused, Denied, Refused};
use crate::App;

const BAD_NAME: Denied = (
    StatusCode::BAD_REQUEST,
    "the name of an application has 1 to 40 letters, digits, '-' and '_', and starts with one of the first two",
);

fn invalid(error: impl std::fmt::Display) -> Refused {
    (StatusCode::UNPROCESSABLE_ENTITY, error.to_string())
}

pub async fn create(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<CreatedApplication>, Refused> {
    let request: NewApplication = serde_json::from_slice(&body).map_err(invalid)?;

    if !valid_name(&request.name) {
        return Err(refused(BAD_NAME));
    }

    request.rules.check().map_err(invalid)?;

    let key = cluster::create_key();
    let created = app.lock().create_application(&caller.cluster, &request.name, digest(&key), request.rules);
    let application = created.map_err(refused)?;

    app.journal.saved().await.map_err(refused)?;

    Ok(Json(CreatedApplication { key, application }))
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
    let rules: Rules = serde_json::from_slice(&body).map_err(invalid)?;

    rules.check().map_err(invalid)?;

    let application = app.lock().set_rules(&caller.cluster, &name, rules).map_err(refused)?;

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
