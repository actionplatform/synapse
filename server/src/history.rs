use std::time::Duration;

use synapse_core::jobs::Wanted;
use synapse_core::limits::Denied;

use crate::App;

const PATIENCE: Duration = Duration::from_secs(30);

/// Brings the tasks of a finished job back to memory when only the database has them.
pub async fn recall(app: &App, cluster: &str, wanted: Wanted) -> Result<(), Denied> {
    let away = app.cluster(cluster).lock().get_mut(cluster).is_some_and(|cluster| cluster.away(&wanted));

    if !away {
        return Ok(());
    }

    if let Some(saved) = app.journal.recall(cluster, wanted, PATIENCE).await? {
        app.cluster(cluster).lock().recall(cluster, saved);
    }

    Ok(())
}

/// Brings back what a request for a new task may need: the job it adds to, and the task that the same request created before.
pub async fn recall_request(
    app: &App,
    cluster: &str,
    application: Option<&str>,
    job: &str,
    key: Option<&str>,
) -> Result<(), Denied> {
    recall(app, cluster, Wanted::Job(job.to_string())).await?;

    let task = app.cluster(cluster).lock().get(cluster).and_then(|cluster| cluster.task_sent(application, key));

    match task {
        Some(task) => recall(app, cluster, Wanted::Task(task)).await,
        None => Ok(()),
    }
}

/// Brings the log of a task back to memory when only the database has it.
pub async fn recall_log(app: &App, cluster: &str, task: u64) -> Result<(), Denied> {
    let absent = app.cluster(cluster).lock().get(cluster).and_then(|cluster| cluster.absent_log(task));

    let Some(place) = absent else {
        return Ok(());
    };

    if let Some(bytes) = app.journal.read(place.clone(), PATIENCE).await? {
        app.cluster(cluster).lock().fill(place, bytes);
    }

    Ok(())
}
