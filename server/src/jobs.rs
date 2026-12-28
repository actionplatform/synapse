use std::time::SystemTime;

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use synapse_core::jobs::{JobDetail, JobPage, JobQuery, TaskPage, TaskQuery, Wanted, NO_JOB, NO_TASK};
use synapse_core::limits::Denied;
use synapse_core::state::{millis, Cluster};
use synapse_protocol::{FreedStorage, JobInfo, TaskInfo};

use crate::auth::Caller;
use crate::{history, App};

#[derive(Deserialize)]
pub struct JobView {
    /// The counts alone, for a caller that asks again and again.
    #[serde(default)]
    compact: bool,
    /// Lists only the tasks that ended at or after this time of the server, in milliseconds.
    since: Option<u64>,
}

#[derive(Serialize)]
pub struct Listing {
    #[serde(flatten)]
    info: JobInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    now: Option<u64>,
}

pub async fn job(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    Query(view): Query<JobView>,
) -> Result<Json<Listing>, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Job(id.clone())).await?;

    let slot = app.cluster(&caller.cluster);
    let store = slot.lock();

    let empty = Cluster::default();
    let cluster = store.get(&caller.cluster).unwrap_or(&empty);
    let now = view.since.map(|_| millis(SystemTime::now()));
    let mut info = cluster.job_info(&id);

    if let Some(since) = view.since {
        cluster.keep_ended_since(&mut info, since);
    }

    if view.compact {
        info.tasks.clear();
    }

    Ok(Json(Listing { info, now }))
}

pub async fn cancel(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<StatusCode, Denied> {
    app.cluster(&caller.cluster).lock().cancel_job(&caller.cluster, &id)?;
    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn free(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<FreedStorage>, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Job(id.clone())).await?;

    let freed_bytes = app.cluster(&caller.cluster).lock().free_job(&caller.cluster, &id)?;

    app.journal.saved().await?;

    Ok(Json(FreedStorage { freed_bytes }))
}

pub async fn jobs(State(app): State<App>, Extension(caller): Extension<Caller>) -> Result<Json<Vec<JobInfo>>, Denied> {
    let sender = caller.application.as_deref();
    let recent =
        app.cluster(&caller.cluster).lock().get(&caller.cluster).map(|cluster| cluster.recent(sender)).unwrap_or_default();

    for id in &recent {
        history::recall(&app, &caller.cluster, Wanted::Job(id.clone())).await?;
    }

    let slot = app.cluster(&caller.cluster);
    let store = slot.lock();

    let Some(cluster) = store.get(&caller.cluster) else {
        return Ok(Json(Vec::new()));
    };

    Ok(Json(recent.iter().filter(|id| cluster.jobs.contains(id)).map(|id| cluster.job_info(id)).collect()))
}

pub async fn history_jobs(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(mut query): Query<JobQuery>,
) -> Json<JobPage> {
    query.application = caller.application.or(query.application);

    let slot = app.cluster(&caller.cluster);
    let store = slot.lock();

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
    app.cluster(&caller.cluster).lock().get(&caller.cluster).ok_or(NO_JOB)?.job_detail(&id).map(Json)
}

pub async fn history_tasks(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(job): Path<String>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<TaskPage>, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Job(job.clone())).await?;

    app.cluster(&caller.cluster).lock().get(&caller.cluster).ok_or(NO_JOB)?.task_page(&job, &query).map(Json)
}

pub async fn history_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((job, id)): Path<(String, u64)>,
) -> Result<Json<TaskInfo>, Denied> {
    history::recall(&app, &caller.cluster, Wanted::Job(job.clone())).await?;

    app.cluster(&caller.cluster)
        .lock()
        .get(&caller.cluster)
        .and_then(|cluster| cluster.task_of(&job, id))
        .map(Json)
        .ok_or(NO_TASK)
}
