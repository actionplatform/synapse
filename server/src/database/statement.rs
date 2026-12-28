use std::time::{Duration, UNIX_EPOCH};

use super::value::Value;
use synapse_core::journal::Change;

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

/// What a change writes, in SQL that PostgreSQL and SQLite share.
pub fn statements(change: &Change) -> Vec<Statement<'_>> {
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
        } => vec![
            ensure_cluster(cluster),
            statement!(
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
            ),
        ],
        Change::DropApplication { cluster, name } => {
            vec![statement!("DELETE FROM applications WHERE cluster_id = $1 AND name = $2", cluster, name)]
        }
        Change::NewWorkflow {
            cluster,
            id,
            spec,
            progress,
            created,
        } => vec![
            ensure_cluster(cluster),
            statement!(
                "INSERT INTO workflows (cluster_id, id, spec, progress, created_at, changed_at) \
                 VALUES ($1, $2, $3, $4, $5, $5) ON CONFLICT DO NOTHING",
                cluster,
                id,
                spec,
                progress,
                *created,
            ),
        ],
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
        } => vec![
            ensure_cluster(cluster),
            statement!(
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
            ),
        ],
        Change::ForgetNodes { before } => {
            vec![statement!("DELETE FROM nodes WHERE seen_at <= $1", at(*before))]
        }
        Change::Module {
            cluster,
            sha,
            bytes,
            used,
        } => vec![
            ensure_cluster(cluster),
            statement!(
                "INSERT INTO modules (cluster_id, sha, used_at, data) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (cluster_id, sha) DO UPDATE SET used_at = excluded.used_at",
                cluster,
                sha,
                *used,
                bytes,
            ),
        ],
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
        } => vec![
            statement!(
                "INSERT INTO clusters (id, next_task) VALUES ($1, $2) \
                 ON CONFLICT (id) DO UPDATE SET next_task = excluded.next_task",
                cluster,
                *id,
            ),
            statement!(
                "INSERT INTO jobs (cluster_id, id, created_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                cluster,
                job,
                *changed,
            ),
            statement!(
                "INSERT INTO tasks (cluster_id, id, job_id, spec, status, changed_at, max_attempts, events) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT DO NOTHING",
                cluster,
                *id,
                job,
                spec,
                *status,
                *changed,
                *max_attempts,
                events,
            ),
        ],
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
                 max_attempts = $9, retry_at = $10, quarantined = $11, votes = $12, started_at = $13, events = $14, losses = $15, lease = $16 \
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
                events,
                *losses,
                lease.as_ref(),
            );

            let stale = match *status {
                "pending" => "out",
                "done" | "failed" if !quarantined => "in",
                _ => return vec![update],
            };

            vec![
                update,
                statement!("DELETE FROM blobs WHERE cluster_id = $1 AND task_id = $2 AND direction = $3", cluster, *id, stale,),
            ]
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
        Change::DropJob { cluster, job } => {
            vec![statement!("DELETE FROM jobs WHERE cluster_id = $1 AND id = $2", cluster, job)]
        }
    }
}
