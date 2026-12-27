use std::io;
use std::pin::pin;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use futures_util::TryStreamExt;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;
use tokio_postgres::{Client, Config, Error, NoTls, Transaction};

use crate::auth::Registry;
use crate::journal::{Change, Message};
use crate::store::{SavedTask, Store};

const SCHEMA: &str = include_str!("schema.sql");
const LOCK: &str = "SELECT pg_try_advisory_lock(hashtext('synapse ' || coalesce(current_schema(), ''))::bigint)";
const BATCH: usize = 256;
const PATIENCE: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(500);
const TRANSIENT: [&str; 7] = ["08", "25", "40", "53", "55", "57", "58"];

pub struct Database {
    config: Config,
    client: Client,
    generation: i64,
}

fn failed(reason: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("database: {reason}"))
}

fn transient(error: &Error) -> bool {
    error.code().is_none_or(|state| TRANSIENT.iter().any(|class| state.code().starts_with(class)))
}

fn number(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

async fn connect(config: &Config) -> Result<Client, Error> {
    let (client, connection) = config.connect(NoTls).await?;

    tokio::spawn(async move {
        let _ = connection.await;
    });

    Ok(client)
}

/// Connects and takes the lock that keeps a second server away from the same state.
async fn claim(config: &Config, deadline: Instant) -> io::Result<Client> {
    loop {
        let reason = match connect(config).await {
            Ok(client) => match client.query_one(LOCK, &[]).await {
                Ok(row) if row.get(0) => return Ok(client),
                Ok(_) => "another server is using it".to_string(),
                Err(error) => error.to_string(),
            },
            Err(error) => error.to_string(),
        };

        if Instant::now() >= deadline {
            return Err(failed(reason));
        }

        tokio::time::sleep(PAUSE).await;
    }
}

impl Database {
    pub async fn open(url: &str) -> io::Result<Self> {
        let mut config: Config = url.parse().map_err(|_| failed("DATABASE_URL is not a valid PostgreSQL address"))?;

        config
            .application_name("synapse")
            .connect_timeout(Duration::from_secs(5))
            .tcp_user_timeout(Duration::from_secs(30))
            .keepalives_idle(Duration::from_secs(30));

        let client = claim(&config, Instant::now() + PATIENCE).await?;

        client.batch_execute(SCHEMA).await.map_err(failed)?;

        let row = client
            .query_one(
                "INSERT INTO synapse_server (id, generation) VALUES (1, 1) \
                 ON CONFLICT (id) DO UPDATE SET generation = synapse_server.generation + 1 RETURNING generation",
                &[],
            )
            .await
            .map_err(failed)?;

        Ok(Self {
            config,
            client,
            generation: row.get(0),
        })
    }

    pub async fn load(&self, registry: &Registry, store: &mut Store) -> io::Result<()> {
        self.read(registry, store).await.map_err(failed)?;
        store.requeue_interrupted();

        Ok(())
    }

    async fn read(&self, registry: &Registry, store: &mut Store) -> Result<(), Error> {
        for row in self.client.query("SELECT cluster_id, key, revoked, seen_at, drained FROM nodes", &[]).await? {
            let seen: SystemTime = row.get(3);
            let seen = seen.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());

            registry.restore(row.get(0), row.get(1), row.get(2), row.get(4), seen);
        }

        for row in self.client.query("SELECT id, next_task FROM clusters", &[]).await? {
            store.restore_cluster(row.get(0), row.get::<_, i64>(1) as u64);
        }

        let modules = self.client.query_raw("SELECT cluster_id, sha, data, used_at FROM modules", no_values()).await?;
        let mut modules = pin!(modules);

        while let Some(row) = modules.try_next().await? {
            store.restore_module(row.get(0), row.get(1), Bytes::copy_from_slice(row.get(2)), row.get(3));
        }

        for row in self.client.query("SELECT cluster_id, node, module, valid, invalid FROM trust", &[]).await? {
            store.restore_trust(
                row.get(0),
                row.get(1),
                row.get(2),
                row.get::<_, i64>(3) as u64,
                row.get::<_, i64>(4) as u64,
            );
        }

        let tasks = self
            .client
            .query(
                "SELECT cluster_id, id, spec::text, status, attempts, node, elapsed_ms, outcome, changed_at, \
                 max_attempts, retry_at, quarantined, votes, started_at, events FROM tasks",
                &[],
            )
            .await?;

        for row in tasks {
            store.restore_task(
                row.get(0),
                row.get::<_, i64>(1) as u64,
                SavedTask {
                    spec: row.get(2),
                    status: row.get(3),
                    attempts: row.get::<_, i32>(4) as u32,
                    node: row.get(5),
                    elapsed_ms: row.get::<_, Option<i64>>(6).map(|elapsed| elapsed as u64),
                    outcome: row.get(7),
                    changed: row.get(8),
                    max_attempts: row.get::<_, i32>(9) as u32,
                    retry_at: row.get(10),
                    quarantined: row.get(11),
                    votes: row.get(12),
                    started: row.get(13),
                    events: row.get(14),
                },
            );
        }

        for row in self.client.query("SELECT cluster_id, id, created_at FROM jobs", &[]).await? {
            store.restore_job(row.get(0), row.get(1), row.get(2));
        }

        let workflows = self
            .client
            .query("SELECT cluster_id, id, spec::text, progress::text, created_at, changed_at FROM workflows", &[])
            .await?;

        for row in workflows {
            store.restore_workflow(row.get(0), row.get(1), [row.get(2), row.get(3)], row.get(4), row.get(5));
        }

        let files = self
            .client
            .query_raw("SELECT cluster_id, task_id, direction = 'out', name, data FROM blobs", no_values())
            .await?;
        let mut files = pin!(files);

        while let Some(row) = files.try_next().await? {
            store.restore_file(
                row.get(0),
                row.get::<_, i64>(1) as u64,
                row.get(2),
                row.get(3),
                Bytes::copy_from_slice(row.get(4)),
            );
        }

        Ok(())
    }

    /// Writes the changes in order until the journal closes. Returns the error when the database is gone for good.
    pub async fn write_all(mut self, mut inbox: UnboundedReceiver<Message>) -> io::Result<()> {
        let mut messages = Vec::new();

        while inbox.recv_many(&mut messages, BATCH).await > 0 {
            let mut changes = Vec::new();
            let mut waiting = Vec::new();

            for message in messages.drain(..) {
                match message {
                    Message::Change(change) => changes.push(*change),
                    Message::Flush(done) => waiting.push(done),
                }
            }

            let saved = self.save(&changes).await?;

            for done in waiting {
                let _ = done.send(saved);
            }
        }

        Ok(())
    }

    async fn save(&mut self, changes: &[Change]) -> io::Result<bool> {
        if changes.is_empty() || self.save_together(changes).await? {
            return Ok(true);
        }

        let mut saved = true;

        for change in changes.chunks(1) {
            saved &= self.save_together(change).await?;
        }

        Ok(saved)
    }

    async fn save_together(&mut self, changes: &[Change]) -> io::Result<bool> {
        let deadline = Instant::now() + PATIENCE;

        loop {
            let Err(error) = self.write(changes).await else {
                return Ok(true);
            };

            if !transient(&error) {
                eprintln!("database: a change was refused: {error}");

                return Ok(false);
            }

            if Instant::now() >= deadline {
                return Err(failed(error));
            }

            tokio::time::sleep(PAUSE).await;

            if self.client.is_closed() {
                self.reconnect(deadline).await?;
            }
        }
    }

    async fn reconnect(&mut self, deadline: Instant) -> io::Result<()> {
        self.client = claim(&self.config, deadline).await?;

        let row = self.client.query_one("SELECT generation FROM synapse_server", &[]).await.map_err(failed)?;

        if row.get::<_, i64>(0) != self.generation {
            return Err(failed("another server took over the state"));
        }

        Ok(())
    }

    async fn write(&mut self, changes: &[Change]) -> Result<(), Error> {
        let transaction = self.client.transaction().await?;

        for change in changes.iter().flat_map(Change::parts) {
            apply(&transaction, change).await?;
        }

        transaction.commit().await
    }
}

fn no_values() -> [i32; 0] {
    []
}

async fn ensure_cluster(transaction: &Transaction<'_>, cluster: &str) -> Result<(), Error> {
    transaction
        .execute("INSERT INTO clusters (id) VALUES ($1) ON CONFLICT DO NOTHING", &[&cluster])
        .await
        .map(drop)
}

async fn apply(transaction: &Transaction<'_>, change: &Change) -> Result<(), Error> {
    match change {
        Change::Together(_) => {}
        Change::NewWorkflow {
            cluster,
            id,
            spec,
            progress,
            created,
        } => {
            ensure_cluster(transaction, cluster).await?;

            transaction
                .execute(
                    "INSERT INTO workflows (cluster_id, id, spec, progress, created_at, changed_at) \
                     VALUES ($1, $2, $3::text::json, $4::text::json, $5, $5) ON CONFLICT DO NOTHING",
                    &[cluster, id, spec, progress, created],
                )
                .await?;
        }
        Change::Workflow {
            cluster,
            id,
            progress,
            changed,
        } => {
            transaction
                .execute(
                    "UPDATE workflows SET progress = $3::text::json, changed_at = $4 WHERE cluster_id = $1 AND id = $2",
                    &[cluster, id, progress, changed],
                )
                .await?;
        }
        Change::DropWorkflow { cluster, id } => {
            transaction.execute("DELETE FROM workflows WHERE cluster_id = $1 AND id = $2", &[cluster, id]).await?;
        }
        Change::Node {
            cluster,
            key,
            revoked,
            drained,
            seen,
        } => {
            ensure_cluster(transaction, cluster).await?;

            transaction
                .execute(
                    "INSERT INTO nodes (cluster_id, key, revoked, seen_at, drained) VALUES ($1, $2, $3, $4, $5) \
                     ON CONFLICT (cluster_id, key) DO UPDATE \
                     SET revoked = excluded.revoked, seen_at = excluded.seen_at, drained = excluded.drained",
                    &[cluster, key, revoked, &at(*seen), drained],
                )
                .await?;
        }
        Change::ForgetNodes { before } => {
            transaction.execute("DELETE FROM nodes WHERE seen_at <= $1", &[&at(*before)]).await?;

            transaction
                .execute(
                    "DELETE FROM clusters \
                     WHERE NOT EXISTS (SELECT 1 FROM nodes WHERE cluster_id = clusters.id) \
                     AND NOT EXISTS (SELECT 1 FROM modules WHERE cluster_id = clusters.id) \
                     AND NOT EXISTS (SELECT 1 FROM jobs WHERE cluster_id = clusters.id) \
                     AND NOT EXISTS (SELECT 1 FROM workflows WHERE cluster_id = clusters.id)",
                    &[],
                )
                .await?;
        }
        Change::Module {
            cluster,
            sha,
            bytes,
            used,
        } => {
            ensure_cluster(transaction, cluster).await?;

            transaction
                .execute(
                    "INSERT INTO modules (cluster_id, sha, used_at, data) VALUES ($1, $2, $3, $4) \
                     ON CONFLICT (cluster_id, sha) DO UPDATE SET used_at = excluded.used_at",
                    &[cluster, sha, used, &bytes.as_ref()],
                )
                .await?;
        }
        Change::UseModule { cluster, sha, used } => {
            transaction
                .execute(
                    "UPDATE modules SET used_at = $3 WHERE cluster_id = $1 AND sha = $2",
                    &[cluster, sha, used],
                )
                .await?;
        }
        Change::DropModule { cluster, sha } => {
            transaction.execute("DELETE FROM modules WHERE cluster_id = $1 AND sha = $2", &[cluster, sha]).await?;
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
        } => {
            transaction
                .execute(
                    "INSERT INTO clusters (id, next_task) VALUES ($1, $2) \
                     ON CONFLICT (id) DO UPDATE SET next_task = excluded.next_task",
                    &[cluster, &number(*id)],
                )
                .await?;

            transaction
                .execute(
                    "INSERT INTO jobs (cluster_id, id, created_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                    &[cluster, job, changed],
                )
                .await?;

            transaction
                .execute(
                    "INSERT INTO tasks (cluster_id, id, job_id, spec, status, changed_at, max_attempts, events) \
                     VALUES ($1, $2, $3, $4::text::json, $7, $5, $6, $8) ON CONFLICT DO NOTHING",
                    &[cluster, &number(*id), job, spec, changed, &(*max_attempts as i32), status, events],
                )
                .await?;
        }
        Change::Task {
            cluster,
            id,
            status,
            attempts,
            max_attempts,
            retry_at,
            quarantined,
            votes,
            node,
            elapsed_ms,
            outcome,
            changed,
            started,
            events,
        } => {
            let id = number(*id);

            transaction
                .execute(
                    "UPDATE tasks SET status = $3, attempts = $4, node = $5, elapsed_ms = $6, outcome = $7, changed_at = $8, \
                     max_attempts = $9, retry_at = $10, quarantined = $11, votes = $12, started_at = $13, events = $14 \
                     WHERE cluster_id = $1 AND id = $2",
                    &[
                        cluster,
                        &id,
                        status,
                        &(*attempts as i32),
                        node,
                        &elapsed_ms.map(number),
                        outcome,
                        changed,
                        &(*max_attempts as i32),
                        retry_at,
                        quarantined,
                        votes,
                        started,
                        events,
                    ],
                )
                .await?;

            let stale = match *status {
                "pending" => "out",
                "done" | "failed" if !quarantined => "in",
                _ => return Ok(()),
            };

            transaction
                .execute(
                    "DELETE FROM blobs WHERE cluster_id = $1 AND task_id = $2 AND direction = $3",
                    &[cluster, &id, &stale],
                )
                .await?;
        }
        Change::File {
            cluster,
            task,
            direction,
            name,
            bytes,
        } => {
            transaction
                .execute(
                    "INSERT INTO blobs (cluster_id, task_id, direction, name, data) \
                     SELECT cluster_id, id, $3::text, $4::text, $5::bytea FROM tasks WHERE cluster_id = $1 AND id = $2 \
                     ON CONFLICT (cluster_id, task_id, direction, name) DO UPDATE SET data = excluded.data",
                    &[cluster, &number(*task), direction, name, &bytes.as_ref()],
                )
                .await?;
        }
        Change::Trust {
            cluster,
            node,
            module,
            valid,
            invalid,
        } => {
            transaction
                .execute(
                    "INSERT INTO trust (cluster_id, node, module, valid, invalid) \
                     SELECT cluster_id, $2::text, sha, $4::bigint, $5::bigint FROM modules WHERE cluster_id = $1 AND sha = $3 \
                     ON CONFLICT (cluster_id, node, module) DO UPDATE SET valid = excluded.valid, invalid = excluded.invalid",
                    &[cluster, node, module, &number(*valid), &number(*invalid)],
                )
                .await?;
        }
        Change::DropTrust { cluster, node } => {
            transaction.execute("DELETE FROM trust WHERE cluster_id = $1 AND node = $2", &[cluster, node]).await?;
        }
        Change::DropJob { cluster, job } => {
            transaction.execute("DELETE FROM jobs WHERE cluster_id = $1 AND id = $2", &[cluster, job]).await?;
        }
        Change::DropCluster { cluster } => {
            transaction
                .execute(
                    "DELETE FROM clusters WHERE id = $1 \
                     AND NOT EXISTS (SELECT 1 FROM nodes WHERE cluster_id = $1) \
                     AND NOT EXISTS (SELECT 1 FROM modules WHERE cluster_id = $1) \
                     AND NOT EXISTS (SELECT 1 FROM jobs WHERE cluster_id = $1) \
                     AND NOT EXISTS (SELECT 1 FROM workflows WHERE cluster_id = $1)",
                    &[cluster],
                )
                .await?;
        }
    }

    Ok(())
}
