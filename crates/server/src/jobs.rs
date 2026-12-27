use std::time::SystemTime;

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use synapse_protocol::{JobInfo, TaskInfo};

use crate::auth::Caller;
use crate::history::{self, JobDetail, JobPage, JobQuery, TaskPage, TaskQuery};
use crate::journal::Change;
use crate::limits::Denied;
use crate::store::{Cluster, Task};
use crate::{App, NO_TASK};

const RECENT_JOBS: usize = 10;
const NO_JOB: Denied = (StatusCode::NOT_FOUND, "no such job");
const ENDED: Denied = (StatusCode::CONFLICT, "the job already ended");

pub async fn job(State(app): State<App>, Extension(caller): Extension<Caller>, Path(id): Path<String>) -> Json<JobInfo> {
    let store = app.lock();

    Json(match store.get(&caller.cluster) {
        Some(cluster) => cluster.job_info(&id),
        None => Cluster::default().job_info(&id),
    })
}

pub async fn cancel(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<StatusCode, Denied> {
    {
        let mut store = app.lock();
        let cluster = store.get_mut(&caller.cluster).filter(|cluster| cluster.jobs.contains(&id)).ok_or(NO_JOB)?;
        let cancelled = cluster.cancel_job(&id);

        if cancelled.is_empty() {
            return Err(ENDED);
        }

        cluster.journal.record(|| Change::Together(cancelled.iter().filter_map(|task| cluster.task_change(*task)).collect()));

        cluster.recount();
        store.advance(&caller.cluster);
    }

    app.journal.saved().await?;

    Ok(StatusCode::OK)
}

pub async fn jobs(State(app): State<App>, Extension(caller): Extension<Caller>) -> Json<Vec<JobInfo>> {
    let store = app.lock();

    let Some(cluster) = store.get(&caller.cluster) else {
        return Json(Vec::new());
    };

    let mut ids: Vec<&str> = Vec::new();

    let sender = caller.application.as_deref();
    let shown = |task: &&Task| sender.is_none() || task.spec.application.as_deref() == sender;

    for task in cluster.tasks.values().rev().filter(shown) {
        let id = task.spec.job_id.as_str();

        if !ids.contains(&id) {
            ids.push(id);
        }

        if ids.len() == RECENT_JOBS {
            break;
        }
    }

    Json(ids.into_iter().map(|id| cluster.job_info(id)).collect())
}

pub async fn history_jobs(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(mut query): Query<JobQuery>,
) -> Json<JobPage> {
    query.application = caller.application.or(query.application);

    let store = app.lock();

    Json(match store.get(&caller.cluster) {
        Some(cluster) => cluster.jobs.page(&query, |job, node| cluster.ran_on(job, node)),
        None => history::Jobs::default().page(&query, |_, _| false),
    })
}

pub async fn history_job(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<JobDetail>, Denied> {
    let store = app.lock();
    let job = store.get(&caller.cluster).and_then(|cluster| cluster.jobs.get(&id)).ok_or(NO_JOB)?;

    Ok(Json(JobDetail {
        job: job.summary(&id),
        now: history::millis(SystemTime::now()),
    }))
}

pub async fn history_tasks(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(job): Path<String>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<TaskPage>, Denied> {
    app.lock().get(&caller.cluster).and_then(|cluster| cluster.task_page(&job, &query)).map(Json).ok_or(NO_JOB)
}

pub async fn history_task(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((job, id)): Path<(String, u64)>,
) -> Result<Json<TaskInfo>, Denied> {
    app.lock().get(&caller.cluster).and_then(|cluster| cluster.task_of(&job, id)).map(Json).ok_or(NO_TASK)
}
