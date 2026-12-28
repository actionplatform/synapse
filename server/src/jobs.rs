use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use synapse_core::jobs::{JobDetail, JobPage, JobQuery, TaskPage, TaskQuery, NO_JOB, NO_TASK};
use synapse_core::limits::Denied;
use synapse_core::state::Cluster;
use synapse_protocol::{JobInfo, TaskInfo};

use crate::auth::Caller;
use crate::App;

#[derive(Deserialize)]
pub struct JobView {
    /// The counts alone, for a caller that asks again and again.
    #[serde(default)]
    compact: bool,
}

pub async fn job(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    Query(view): Query<JobView>,
) -> Json<JobInfo> {
    let store = app.lock();

    let mut info = match store.get(&caller.cluster) {
        Some(cluster) => cluster.job_info(&id),
        None => Cluster::default().job_info(&id),
    };

    if view.compact {
        info.tasks.clear();
    }

    Json(info)
}

pub async fn cancel(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<StatusCode, Denied> {
    app.lock().cancel_job(&caller.cluster, &id)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn jobs(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<Vec<JobInfo>> {
    let store = app.lock();
    let sender = caller.application.as_deref();

    Json(store.get(&caller.cluster).map(|cluster| cluster.recent_jobs(sender)).unwrap_or_default())
}

pub async fn history_jobs(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(mut query): Query<JobQuery>,
) -> Json<JobPage> {
    query.application = caller.application.or(query.application);

    let store = app.lock();

    Json(match store.get(&caller.cluster) {
        Some(cluster) => cluster.job_page(&query),
        None => Cluster::default().job_page(&query),
    })
}

pub async fn history_job(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<JobDetail>, Denied> {
    app.lock().get(&caller.cluster).ok_or(NO_JOB)?.job_detail(&id).map(Json)
}

pub async fn history_tasks(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(job): Path<String>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<TaskPage>, Denied> {
    app.lock().get(&caller.cluster).ok_or(NO_JOB)?.task_page(&job, &query).map(Json)
}

pub async fn history_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((job, id)): Path<(String, u64)>,
) -> Result<Json<TaskInfo>, Denied> {
    app.lock().get(&caller.cluster).and_then(|cluster| cluster.task_of(&job, id)).map(Json).ok_or(NO_TASK)
}
