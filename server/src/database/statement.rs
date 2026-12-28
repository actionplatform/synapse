use std::collections::{HashMap, HashSet};
use std::time::{Duration, UNIX_EPOCH};

use super::value::Value;
use synapse_core::artifacts::Place;
use synapse_core::jobs::LOG_NAME;
use synapse_core::journal::{Change, Events};

pub struct Statement<'a> {
    pub sql: &'static str,
    pub values: Vec<Value<'a>>,
}

impl Statement<'_> {
    pub fn size(&self) -> usize {
        self.values.iter().map(|value| value.size()).sum()
    }
}

macro_rules! statement {
    ($sql:expr $(, $value:expr)* $(,)?) => {
        Statement {
            sql: $sql,
            values: vec![$(Value::from($value)),*],
        }
    };
}

fn ensure_cluster(cluster: &str) -> Statement<'_> {
    statement!("INSERT INTO clusters (id) VALUES ($1) ON CONFLICT DO NOTHING", cluster)
}

fn at(seconds: u64) -> Value<'static> {
    Value::Time(UNIX_EPOCH + Duration::from_secs(seconds))
}

/// Creates a task. PostgreSQL takes many of them at once.
pub const NEW_TASK: &str = "INSERT INTO tasks (cluster_id, id, job_id, spec, status, changed_at, max_attempts, events) \
                            VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT DO NOTHING";

/// Reads the bytes of a file.
pub fn reading(place: &Place) -> Statement<'_> {
    match place {
        Place::Task {
            cluster,
            task,
            output,
            name,
        } => statement!(
            "SELECT data FROM blobs WHERE cluster_id = $1 AND task_id = $2 AND direction = $3 AND name = $4",
            cluster,
            *task,
            if *output { "out" } else { "in" },
            name,
        ),
        Place::Module { cluster, sha } => {
            statement!("SELECT data FROM modules WHERE cluster_id = $1 AND sha = $2", cluster, sha)
        }
    }
}

/// The cluster whose row a change needs first.
fn owner(change: &Change) -> Option<&str> {
    match change {
        Change::Application { cluster, .. }
        | Change::NewWorkflow { cluster, .. }
        | Change::Node { cluster, .. }
        | Change::Module { cluster, .. } => Some(cluster),
        _ => None,
    }
}

/// What a transaction with these changes writes. The rows that several changes share are written once.
pub fn plan(changes: &[Change]) -> Vec<Statement<'_>> {
    let mut counters: HashMap<&str, u64> = HashMap::new();
    let mut clusters: HashSet<&str> = HashSet::new();
    let mut jobs: HashSet<(&str, &str)> = HashSet::new();
    let mut plan = Vec::new();

    for change in changes.iter().flat_map(Change::parts) {
        if let Change::NewTask { cluster, id, .. } = change {
            let last = counters.entry(cluster).or_default();
            *last = (*last).max(*id);
        }
    }

    for change in changes.iter().flat_map(Change::parts) {
        if let Some(cluster) = owner(change).filter(|cluster| clusters.insert(*cluster)) {
            plan.push(ensure_cluster(cluster));
        }

        match change {
            Change::NewTask {
                cluster,
                job,
                changed,
                ..
            } => {
                if let Some(last) = counters.remove(cluster.as_str()) {
                    clusters.insert(cluster);
                    plan.push(statement!(
                        "INSERT INTO clusters (id, next_task) VALUES ($1, $2) \
                         ON CONFLICT (id) DO UPDATE SET next_task = excluded.next_task WHERE clusters.next_task < excluded.next_task",
                        cluster,
                        last,
                    ));
                }

                if jobs.insert((cluster.as_str(), job.as_str())) {
                    plan.push(statement!(
                        "INSERT INTO jobs (cluster_id, id, created_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                        cluster,
                        job,
                        *changed,
                    ));
                }
            }
            Change::DropJob { cluster, job, .. } => {
                jobs.remove(&(cluster.as_str(), job.as_str()));
            }
            _ => {}
        }

        plan.extend(statements(change));
    }

    plan
}

/// Adds the new events of a task, and removes those it no longer keeps.
fn event_statements<'a>(cluster: &'a str, task: u64, events: &'a Events) -> Vec<Statement<'a>> {
    let mut statements: Vec<Statement> = events
        .new
        .iter()
        .zip(events.from..)
        .map(|(event, number)| {
            statement!(
                "INSERT INTO task_events (cluster_id, task_id, number, event) \
                 SELECT cluster_id, id, $3, $4 FROM tasks WHERE cluster_id = $1 AND id = $2 \
                 ON CONFLICT (cluster_id, task_id, number) DO UPDATE SET event = excluded.event",
                cluster,
                task,
                number,
                event,
            )
        })
        .collect();

    if events.first > 0 && !events.new.is_empty() {
        statements.push(statement!(
            "DELETE FROM task_events WHERE cluster_id = $1 AND task_id = $2 AND number < $3",
            cluster,
            task,
            events.first,
        ));
    }

    statements
}

/// What one change writes, in SQL that PostgreSQL and SQLite share.
fn statements(change: &Change) -> Vec<Statement<'_>> {
    match change {
        Change::Together(_) => Vec::new(),
        Change::Cluster {
            cluster,
            email,
            password,
            join_token,
        } => vec![statement!(
            "INSERT INTO clusters (id, email, password, join_token) VALUES ($1, $2, $3, $4) ON CONFLICT (id) DO UPDATE \
             SET email = excluded.email, password = excluded.password, join_token = excluded.join_token",
            cluster,
            email.as_ref(),
            password.as_ref(),
            join_token.as_ref(),
        )],
        Change::Session {
            cluster,
            id,
            expires,
        } => vec![statement!(
            "INSERT INTO sessions (id, cluster_id, expires_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            id,
            cluster,
            at(*expires),
        )],
        Change::DropSession { id } => vec![statement!("DELETE FROM sessions WHERE id = $1", id)],
        Change::DropSessions { cluster } => {
            vec![statement!("DELETE FROM sessions WHERE cluster_id = $1", cluster)]
        }
        Change::ForgetSessions { before } => {
            vec![statement!("DELETE FROM sessions WHERE expires_at <= $1", at(*before))]
        }
        Change::Application {
            cluster,
            name,
            digest,
            rules,
            created,
            day,
            spent_ms,
        } => vec![statement!(
            "INSERT INTO applications (cluster_id, name, digest, rules, created_at, day, spent_ms) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (cluster_id, name) DO UPDATE \
             SET rules = excluded.rules, day = excluded.day, spent_ms = excluded.spent_ms",
            cluster,
            name,
            digest,
            rules,
            *created,
            *day,
            *spent_ms,
        )],
        Change::DropApplication { cluster, name } => {
            vec![statement!("DELETE FROM applications WHERE cluster_id = $1 AND name = $2", cluster, name)]
        }
        Change::NewWorkflow {
            cluster,
            id,
            spec,
            progress,
            created,
        } => vec![statement!(
            "INSERT INTO workflows (cluster_id, id, spec, progress, created_at, changed_at) \
             VALUES ($1, $2, $3, $4, $5, $5) ON CONFLICT DO NOTHING",
            cluster,
            id,
            spec,
            progress,
            *created,
        )],
        Change::Workflow {
            cluster,
            id,
            progress,
            changed,
        } => vec![statement!(
            "UPDATE workflows SET progress = $3, changed_at = $4 WHERE cluster_id = $1 AND id = $2",
            cluster,
            id,
            progress,
            *changed,
        )],
        Change::DropWorkflow { cluster, id } => {
            vec![statement!("DELETE FROM workflows WHERE cluster_id = $1 AND id = $2", cluster, id)]
        }
        Change::Node {
            cluster,
            key,
            revoked,
            drained,
            limits,
            installs,
            seen,
        } => vec![statement!(
            "INSERT INTO nodes (cluster_id, key, revoked, seen_at, drained, limits, installs) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (cluster_id, key) DO UPDATE \
             SET revoked = excluded.revoked, seen_at = excluded.seen_at, drained = excluded.drained, \
             limits = excluded.limits, installs = excluded.installs",
            cluster,
            key,
            *revoked,
            at(*seen),
            *drained,
            limits.as_deref(),
            installs.as_deref(),
        )],
        Change::ForgetNodes { before } => {
            vec![statement!("DELETE FROM nodes WHERE seen_at <= $1", at(*before))]
        }
        Change::Module {
            cluster,
            sha,
            bytes,
            used,
        } => vec![statement!(
            "INSERT INTO modules (cluster_id, sha, used_at, data) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (cluster_id, sha) DO UPDATE SET used_at = excluded.used_at",
            cluster,
            sha,
            *used,
            bytes,
        )],
        Change::UseModule { cluster, sha, used } => {
            vec![statement!("UPDATE modules SET used_at = $3 WHERE cluster_id = $1 AND sha = $2", cluster, sha, *used,)]
        }
        Change::DropModule { cluster, sha } => {
            vec![statement!("DELETE FROM modules WHERE cluster_id = $1 AND sha = $2", cluster, sha)]
        }
        Change::NewTask {
            cluster,
            id,
            job,
            spec,
            status,
            max_attempts,
            changed,
            events,
        } => vec![statement!(NEW_TASK, cluster, *id, job, spec, *status, *changed, *max_attempts, events)],
        Change::Task {
            cluster,
            id,
            status,
            attempts,
            max_attempts,
            losses,
            retry_at,
            quarantined,
            votes,
            node,
            elapsed_ms,
            outcome,
            changed,
            started,
            events,
            lease,
        } => {
            let update = statement!(
                "UPDATE tasks SET status = $3, attempts = $4, node = $5, elapsed_ms = $6, outcome = $7, changed_at = $8, \
                 max_attempts = $9, retry_at = $10, quarantined = $11, votes = $12, started_at = $13, losses = $14, lease = $15 \
                 WHERE cluster_id = $1 AND id = $2",
                cluster,
                *id,
                *status,
                *attempts,
                node.as_ref(),
                *elapsed_ms,
                outcome.as_ref(),
                *changed,
                *max_attempts,
                *retry_at,
                *quarantined,
                votes,
                *started,
                *losses,
                lease.as_ref(),
            );
            let mut written = vec![update];

            written.extend(event_statements(cluster, *id, events));

            let stale = match *status {
                "pending" => "out",
                "done" | "failed" if !quarantined => "in",
                _ => return written,
            };

            written.push(statement!(
                "DELETE FROM blobs WHERE cluster_id = $1 AND task_id = $2 AND direction = $3",
                cluster,
                *id,
                stale,
            ));

            written
        }
        Change::File {
            cluster,
            task,
            direction,
            name,
            bytes,
        } => vec![statement!(
            "INSERT INTO blobs (cluster_id, task_id, direction, name, data) \
             SELECT cluster_id, id, $3, $4, $5 FROM tasks WHERE cluster_id = $1 AND id = $2 \
             ON CONFLICT (cluster_id, task_id, direction, name) DO UPDATE SET data = excluded.data",
            cluster,
            *task,
            *direction,
            name,
            bytes,
        )],
        Change::DropOutputs { cluster, task, .. } => vec![statement!(
            "DELETE FROM blobs WHERE cluster_id = $1 AND task_id = $2 AND direction = $3 AND name <> $4",
            cluster,
            *task,
            "out",
            LOG_NAME,
        )],
        Change::Trust {
            cluster,
            node,
            module,
            valid,
            invalid,
        } => vec![statement!(
            "INSERT INTO trust (cluster_id, node, module, valid, invalid) \
             SELECT cluster_id, $2, sha, $4, $5 FROM modules WHERE cluster_id = $1 AND sha = $3 \
             ON CONFLICT (cluster_id, node, module) DO UPDATE SET valid = excluded.valid, invalid = excluded.invalid",
            cluster,
            node,
            module,
            *valid,
            *invalid,
        )],
        Change::DropTrust { cluster, node } => {
            vec![statement!("DELETE FROM trust WHERE cluster_id = $1 AND node = $2", cluster, node)]
        }
        Change::DropFiles {
            cluster, job, most, ..
        } => vec![statement!(
            "DELETE FROM blobs WHERE cluster_id = $1 AND (task_id, direction, name) IN \
             (SELECT blobs.task_id, blobs.direction, blobs.name FROM tasks \
             JOIN blobs ON blobs.cluster_id = tasks.cluster_id AND blobs.task_id = tasks.id \
             WHERE tasks.cluster_id = $1 AND tasks.job_id = $2 LIMIT $3)",
            cluster,
            job,
            *most,
        )],
        Change::DropJob { cluster, job, .. } => {
            vec![statement!("DELETE FROM jobs WHERE cluster_id = $1 AND id = $2", cluster, job)]
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn new_task(cluster: &str, id: u64, job: &str) -> Change {
        Change::NewTask {
            cluster: cluster.into(),
            id,
            job: job.into(),
            spec: "{}".into(),
            status: "pending",
            max_attempts: 1,
            changed: UNIX_EPOCH,
            events: "[]".into(),
        }
    }

    fn tables(changes: &[Change]) -> Vec<&'static str> {
        plan(changes).iter().map(|statement| statement.sql.split(' ').nth(2).unwrap()).collect()
    }

    #[test]
    fn a_job_of_many_tasks_writes_its_shared_rows_once() {
        let tasks = Change::Together((1..=2000).map(|id| new_task("one", id, "job")).collect());
        let changes = [tasks];
        let plan = plan(&changes);

        assert_eq!(plan.len(), 2002);
        assert_eq!(plan[0].values, [Value::Text("one"), Value::Number(2000)]);
        assert!(plan[1].sql.starts_with("INSERT INTO jobs"));
        assert!(plan[2..].iter().all(|statement| statement.sql == NEW_TASK));
    }

    #[test]
    fn each_cluster_and_each_job_that_comes_back_gets_its_rows() {
        let drop = Change::DropJob {
            cluster: "one".into(),
            job: "job".into(),
            bytes: 0,
        };
        let workflow = |cluster: &str| Change::NewWorkflow {
            cluster: cluster.into(),
            id: "workflow".into(),
            spec: "{}".into(),
            progress: "{}".into(),
            created: UNIX_EPOCH,
        };

        assert_eq!(
            tables(&[new_task("one", 1, "job"), workflow("one"), drop, new_task("one", 2, "job"), new_task("two", 1, "job")]),
            ["clusters", "jobs", "tasks", "workflows", "jobs", "jobs", "tasks", "clusters", "jobs", "tasks"]
        );
        assert_eq!(
            tables(&[workflow("one"), workflow("one"), workflow("two")]),
            ["clusters", "workflows", "workflows", "clusters", "workflows"]
        );
    }
}
