mod directory;
mod postgres;
mod sqlite;
mod statement;
mod tls;
mod value;

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use synapse_core::accounts::{Application, Owner, Registry};
use synapse_core::artifacts::{Content, Place};
use synapse_core::jobs::{SavedJob, SavedTasks, Wanted};
use synapse_core::journal::{is_repair, Change, Inbox, Lost, Message};
use synapse_core::nodes::Rules;
use synapse_core::state::{SavedTask, Store};
use synapse_protocol::NodeLimits;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot::Sender;
use tokio::task::block_in_place;
use tokio::time::{timeout, Instant};

pub use directory::{Directory, View};
use postgres::Postgres;
use sqlite::Sqlite;
use statement::{reading, Statement};
use value::{Row, Value};

use crate::metrics::Metrics;
use crate::part::Part;

/// The pattern of the ids of all clusters.
pub const EVERY: &str = "%";

const BATCH: usize = 256;
/// Bytes after which a transaction takes no more changes.
const BATCH_BYTES: u64 = 16 << 20;
const PATIENCE: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(500);
/// How long files are read before the next changes are saved.
const READING: Duration = Duration::from_millis(50);
/// How long the database has to answer a check.
const CHECK: Duration = Duration::from_secs(3);

/// Where the server keeps its state.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Storage {
    /// Lost when the server ends.
    #[default]
    Memory,
    /// A file that this server creates and only one server uses at a time.
    Sqlite(PathBuf),
    /// The address of a PostgreSQL database.
    Postgres(String),
}

type Readers<T> = Vec<Sender<Option<T>>>;

/// What requests wait for, in the order it was asked, each with those who wait.
struct Reads<K, T>(VecDeque<(K, Readers<T>)>);

impl<K: PartialEq, T> Reads<K, T> {
    fn new() -> Self {
        Self(VecDeque::new())
    }

    fn add(&mut self, wanted: K, done: Sender<Option<T>>) {
        match self.0.iter_mut().find(|(asked, _)| *asked == wanted) {
            Some((_, readers)) => readers.push(done),
            None => self.0.push_back((wanted, vec![done])),
        }
    }

    /// The next thing that somebody still waits for.
    fn take(&mut self) -> Option<(K, Readers<T>)> {
        while let Some((wanted, mut readers)) = self.0.pop_front() {
            readers.retain(|done| !done.is_closed());

            if !readers.is_empty() {
                return Some((wanted, readers));
            }
        }

        None
    }
}

pub enum Database {
    Sqlite(Sqlite),
    Postgres(Box<Postgres>),
}

pub enum Failure {
    /// The same change may be saved later.
    Passing(String),
    /// The database will never take this change.
    Refused(String),
}

/// The finished jobs by their cluster and id.
type Finished = HashMap<(String, String), SavedJob>;

type Sum = fn(&dyn Row, &mut Finished) -> Result<(), String>;

macro_rules! tasks {
    ($rest:literal) => {
        concat!(
            "SELECT cluster_id, id, spec, status, attempts, node, elapsed_ms, outcome, changed_at, \
             max_attempts, retry_at, quarantined, votes, started_at, events, losses, lease FROM tasks ",
            $rest
        )
    };
}

/// The rows of a table that belong to a task of a job which is not over.
macro_rules! of_open_jobs {
    ($select:literal, $rest:literal) => {
        concat!(
            $select,
            " WHERE cluster_id LIKE $1 AND (cluster_id, task_id) IN (SELECT cluster_id, id FROM tasks \
             WHERE cluster_id LIKE $1 AND (cluster_id, job_id) IN (SELECT cluster_id, job_id FROM tasks \
             WHERE cluster_id LIKE $1 AND (status NOT IN ('done', 'failed') OR quarantined))) ",
            $rest
        )
    };
}

/// What the start reads of the jobs whose tasks all ended. The rows of their tasks stay in the database.
const SUMMARIES: [(&str, Sum); 4] = [
    (
        "SELECT totals.cluster_id AS cluster_id, totals.job_id AS job_id, total, newest, done, first_started, last_changed, \
         spec_bytes, tasks.spec AS spec FROM (SELECT cluster_id, job_id, count(*) AS total, min(id) AS oldest, \
         max(id) AS newest, sum(CASE WHEN status = 'done' THEN 1 ELSE 0 END) AS done, min(started_at) AS first_started, \
         max(changed_at) AS last_changed, sum(octet_length(CAST(spec AS TEXT))) AS spec_bytes FROM tasks \
         WHERE cluster_id LIKE $1 GROUP BY cluster_id, job_id \
         HAVING max(CASE WHEN status IN ('done', 'failed') AND NOT quarantined THEN 0 ELSE 1 END) = 0) AS totals \
         JOIN tasks ON tasks.cluster_id = totals.cluster_id AND tasks.id = totals.oldest",
        |row, finished| {
            let mut job = SavedJob::new(row.read("total")?, row.read("newest")?, row.read("done")?, row.read("last_changed")?);

            job.started = row.read("first_started")?;
            job.spec_bytes = row.read("spec_bytes")?;
            job.first = row.read("spec")?;

            finished.insert(place(row)?, job);

            Ok(())
        },
    ),
    ("SELECT DISTINCT cluster_id, job_id, node FROM tasks WHERE cluster_id LIKE $1 AND node IS NOT NULL", |row, finished| {
        if let Some(job) = finished.get_mut(&place(row)?) {
            job.nodes.push(row.read("node")?);
        }

        Ok(())
    }),
    (
        "SELECT tasks.cluster_id AS cluster_id, tasks.job_id AS job_id, count(*) AS files, sum(length(data)) AS file_bytes, \
         sum(octet_length(name)) AS name_bytes FROM blobs \
         JOIN tasks ON tasks.cluster_id = blobs.cluster_id AND tasks.id = blobs.task_id \
         WHERE blobs.cluster_id LIKE $1 GROUP BY tasks.cluster_id, tasks.job_id",
        |row, finished| {
            if let Some(job) = finished.get_mut(&place(row)?) {
                job.files = row.read("files")?;
                job.file_bytes = row.read("file_bytes")?;
                job.name_bytes = row.read("name_bytes")?;
            }

            Ok(())
        },
    ),
    (
        "SELECT cluster_id, job_id, id, spec FROM tasks WHERE cluster_id LIKE $1 \
         AND CAST(spec AS TEXT) LIKE '%\"request_key\":\"%' ORDER BY id",
        |row, finished| {
            if let Some(job) = finished.get_mut(&place(row)?) {
                job.add_key(row.read("id")?, &row.read::<String>("spec")?);
            }

            Ok(())
        },
    ),
];

type Restore = fn(&dyn Row, &Registry, &mut Store) -> Result<(), String>;

const READS: [(&str, Restore); 11] = [
    ("SELECT cluster_id, key, revoked, seen_at, drained, limits, installs FROM nodes \
      WHERE cluster_id LIKE $1", |row, registry, _| {
        let limits: Option<String> = row.read("limits")?;
        let installs: Option<String> = row.read("installs")?;
        let rules = Rules {
            drained: row.read("drained")?,
            limits: limits
                .map_or_else(|| Ok(NodeLimits::default()), |limits| serde_json::from_str(&limits))
                .map_err(|error| error.to_string())?,
            installs: installs
                .map_or_else(|| Ok(Vec::new()), |installs| serde_json::from_str(&installs))
                .map_err(|error| error.to_string())?,
        };

        registry.restore(row.read("cluster_id")?, row.read("key")?, row.read("revoked")?, rules, seconds(row.read("seen_at")?));

        Ok(())
    }),
    ("SELECT id, next_task, email, password, join_token FROM clusters WHERE id LIKE $1", |row, registry, store| {
        let id: String = row.read("id")?;
        let email: Option<String> = row.read("email")?;
        let password: Option<String> = row.read("password")?;
        let join_token: Option<String> = row.read("join_token")?;

        let owner = email.zip(password).zip(join_token).map(|((email, password), join_token)| Owner {
            email,
            password,
            join_token,
        });

        store.restore_cluster(&id, row.read("next_task")?);
        registry.restore_cluster(id, owner);

        Ok(())
    }),
    ("SELECT cluster_id, id, expires_at FROM sessions WHERE cluster_id LIKE $1", |row, registry, _| {
        registry.restore_session(row.read("cluster_id")?, row.read("id")?, seconds(row.read("expires_at")?));

        Ok(())
    }),
    ("SELECT cluster_id, name, digest, rules, created_at, day, spent_ms FROM applications \
      WHERE cluster_id LIKE $1", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;
        let rules: String = row.read("rules")?;

        let application = Application {
            digest: row.read("digest")?,
            rules: serde_json::from_str(&rules).map_err(|error| format!("the rules of an application: {error}"))?,
            created: row.read("created_at")?,
            day: row.read("day")?,
            spent_ms: row.read("spent_ms")?,
        };

        store.restore_application(&cluster, row.read("name")?, application);

        Ok(())
    }),
    (
        "SELECT cluster_id, sha, used_at, length(data) AS size, \
         CASE WHEN length(data) <= 65536 OR CAST(substr(data, 1, 1) AS TEXT) IN ('{', '\\x7b') THEN data END AS data FROM modules \
         WHERE cluster_id LIKE $1",
        |row, _, store| {
            let cluster: String = row.read("cluster_id")?;

            store.restore_module(&cluster, row.read("sha")?, content(row)?, row.read("used_at")?);

            Ok(())
        },
    ),
    ("SELECT cluster_id, node, module, valid, invalid FROM trust WHERE cluster_id LIKE $1", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;

        store.restore_trust(&cluster, row.read("node")?, row.read("module")?, row.read("valid")?, row.read("invalid")?);

        Ok(())
    }),
    (
        tasks!(
            "WHERE cluster_id LIKE $1 AND (cluster_id, job_id) IN (SELECT cluster_id, job_id FROM tasks \
             WHERE cluster_id LIKE $1 AND (status NOT IN ('done', 'failed') OR quarantined)) ORDER BY id"
        ),
        |row, _, store| {
            let cluster: String = row.read("cluster_id")?;

            store.restore_task(&cluster, row.read("id")?, saved_task(row)?);

            Ok(())
        },
    ),
    (
        of_open_jobs!("SELECT cluster_id, task_id, number, event FROM task_events", "ORDER BY cluster_id, task_id, number"),
        |row, _, store| {
            let cluster: String = row.read("cluster_id")?;
            let event: String = row.read("event")?;

            store.restore_event(&cluster, row.read("task_id")?, row.read("number")?, &event);

            Ok(())
        },
    ),
    ("SELECT cluster_id, id, created_at FROM jobs WHERE cluster_id LIKE $1", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;
        let job: String = row.read("id")?;

        store.restore_job(&cluster, &job, row.read("created_at")?);

        Ok(())
    }),
    ("SELECT cluster_id, id, spec, progress, created_at, changed_at FROM workflows \
      WHERE cluster_id LIKE $1", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;
        let spec: String = row.read("spec")?;
        let progress: String = row.read("progress")?;

        store.restore_workflow(&cluster, row.read("id")?, [&spec, &progress], row.read("created_at")?, row.read("changed_at")?);

        Ok(())
    }),
    (
        of_open_jobs!(
            "SELECT cluster_id, task_id, direction, name, length(data) AS size, \
             CASE WHEN length(data) <= 65536 OR name = 'output.log' THEN data END AS data FROM blobs",
            ""
        ),
        |row, _, store| {
            let cluster: String = row.read("cluster_id")?;
            let direction: String = row.read("direction")?;

            store.restore_file(&cluster, row.read("task_id")?, direction == "out", row.read("name")?, content(row)?);

            Ok(())
        },
    ),
];

fn place(row: &dyn Row) -> Result<(String, String), String> {
    Ok((row.read("cluster_id")?, row.read("job_id")?))
}

fn saved_task(row: &dyn Row) -> Result<SavedTask, String> {
    Ok(SavedTask {
        spec: row.read("spec")?,
        status: row.read("status")?,
        attempts: row.read("attempts")?,
        node: row.read("node")?,
        elapsed_ms: row.read("elapsed_ms")?,
        outcome: row.read("outcome")?,
        changed: row.read("changed_at")?,
        max_attempts: row.read("max_attempts")?,
        losses: row.read("losses")?,
        retry_at: row.read("retry_at")?,
        quarantined: row.read("quarantined")?,
        votes: row.read("votes")?,
        started: row.read("started_at")?,
        events: row.read("events")?,
        lease: row.read("lease")?,
    })
}

/// A file with its bytes, or with its size when the query left them in the database.
fn content(row: &dyn Row) -> Result<Content, String> {
    Ok(match row.read::<Option<Bytes>>("data")? {
        Some(bytes) => Content::Here(bytes),
        None => Content::Saved(row.read("size")?),
    })
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

fn failed(reason: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("database: {reason}"))
}

fn part_lost(part: Part) -> io::Error {
    failed(format!("the connection that held part {part} ended"))
}

impl Database {
    pub async fn open(storage: &Storage, authority: Option<&Path>) -> io::Result<Option<Self>> {
        Ok(match storage {
            Storage::Memory => None,
            Storage::Sqlite(path) => Some(Self::Sqlite(Sqlite::open(path)?)),
            Storage::Postgres(url) => Some(Self::Postgres(Box::new(Postgres::open(url, authority).await?))),
        })
    }

    /// Takes a part of a state that several servers share, or nothing when another one has it.
    pub async fn open_part(url: &str, authority: Option<&Path>, part: Part) -> io::Result<Option<Self>> {
        Ok(Postgres::open_part(url, authority, part).await?.map(|postgres| Self::Postgres(Box::new(postgres))))
    }

    /// Reads the clusters whose id is like `clusters`, a pattern of SQL.
    pub async fn load(&mut self, clusters: &str, registry: &Registry, store: &mut Store) -> io::Result<()> {
        let mut finished = Finished::new();

        for (sql, sum) in SUMMARIES {
            self.each(sql, vec![clusters.into()], |row| sum(row, &mut finished)).await.map_err(failed)?;
        }

        for ((cluster, job), saved) in finished {
            store.restore_finished(&cluster, &job, saved);
        }

        for (sql, restore) in READS {
            self.each(sql, vec![clusters.into()], |row| restore(row, registry, store)).await.map_err(failed)?;
        }

        for (cluster, job) in store.away_stages() {
            if let Some(saved) = self.recall(&cluster, &Wanted::Job(job)).await.map_err(failed)? {
                store.recall(&cluster, saved);
            }
        }

        for place in store.absent() {
            if let Some(bytes) = self.fetch(&place).await.map_err(failed)? {
                store.fill(place, bytes);
            }
        }

        store.resume(|cluster, key| registry.admitted(cluster, key));

        Ok(())
    }

    async fn each(
        &mut self,
        sql: &str,
        values: Vec<Value<'_>>,
        take: impl FnMut(&dyn Row) -> Result<(), String>,
    ) -> Result<(), String> {
        match self {
            Self::Sqlite(sqlite) => block_in_place(|| sqlite.find(sql, values, take)),
            Self::Postgres(postgres) => postgres.find(sql, values, take).await,
        }
    }

    async fn fetch(&mut self, place: &Place) -> Result<Option<Bytes>, String> {
        let Statement { sql, values } = reading(place);
        let mut found = None;

        let take = |row: &dyn Row| {
            found = Some(row.read("data")?);

            Ok(())
        };

        self.each(sql, values, take).await?;

        Ok(found)
    }

    /// Reads the tasks of a job with their events and the sizes of their files, or nothing when there are none.
    async fn recall(&mut self, cluster: &str, wanted: &Wanted) -> Result<Option<SavedTasks>, String> {
        let mut found = SavedTasks::default();

        match wanted {
            Wanted::Job(job) => found.job = job.clone(),
            Wanted::Task(task) => {
                let take = |row: &dyn Row| {
                    found.job = row.read("job_id")?;

                    Ok(())
                };

                self.each(
                    "SELECT job_id FROM tasks WHERE cluster_id = $1 AND id = $2",
                    vec![cluster.into(), (*task).into()],
                    take,
                )
                .await?;
            }
        }

        let SavedTasks {
            job,
            tasks,
            events,
            files,
        } = &mut found;
        let job = || vec![cluster.into(), job.as_str().into()];

        let take = |row: &dyn Row| {
            tasks.push((row.read("id")?, saved_task(row)?));

            Ok(())
        };

        self.each(tasks!("WHERE cluster_id = $1 AND job_id = $2 ORDER BY id"), job(), take).await?;

        let take = |row: &dyn Row| {
            events.push((row.read("task_id")?, row.read("number")?, row.read("event")?));

            Ok(())
        };

        self.each(
            "SELECT task_id, number, event FROM task_events WHERE cluster_id = $1 AND task_id IN \
             (SELECT id FROM tasks WHERE cluster_id = $1 AND job_id = $2) ORDER BY task_id, number",
            job(),
            take,
        )
        .await?;

        let take = |row: &dyn Row| {
            files.push((row.read("task_id")?, row.read::<String>("direction")? == "out", row.read("name")?, row.read("size")?));

            Ok(())
        };

        self.each(
            "SELECT task_id, direction, name, length(data) AS size FROM blobs WHERE cluster_id = $1 AND task_id IN \
             (SELECT id FROM tasks WHERE cluster_id = $1 AND job_id = $2)",
            job(),
            take,
        )
        .await?;

        Ok(Some(found).filter(|found| !found.tasks.is_empty()))
    }

    /// Reads a file, and once more when the connection had ended.
    async fn reread(&mut self, place: &Place) -> Option<Option<Bytes>> {
        let error = match self.fetch(place).await {
            Ok(found) => return Some(found),
            Err(error) => error,
        };

        if self.answers().await {
            return self.fetch(place).await.ok();
        }

        tracing::error!("database: a file was not read: {error}");

        None
    }

    /// Reads the tasks of a job, and once more when the connection had ended.
    async fn recall_again(&mut self, cluster: &str, wanted: &Wanted) -> Option<Option<SavedTasks>> {
        let mut error = match self.recall(cluster, wanted).await {
            Ok(found) => return Some(found),
            Err(error) => error,
        };

        if self.answers().await {
            error = match self.recall(cluster, wanted).await {
                Ok(found) => return Some(found),
                Err(error) => error,
            };
        }

        tracing::error!("database: the tasks of a job were not read: {error}");

        None
    }

    /// Sends the tasks and the files that somebody still waits for, for a short time. The others wait for the next call.
    async fn answer(&mut self, jobs: &mut Reads<(String, Wanted), SavedTasks>, files: &mut Reads<Place, Bytes>) {
        let started = Instant::now();

        while started.elapsed() < READING {
            let mut idle = true;

            if let Some(((cluster, wanted), readers)) = jobs.take() {
                idle = false;

                if let Some(found) = self.recall_again(&cluster, &wanted).await {
                    for done in readers {
                        let _ = done.send(found.clone());
                    }
                }
            }

            if let Some((place, readers)) = files.take() {
                idle = false;

                if let Some(found) = self.reread(&place).await {
                    for done in readers {
                        let _ = done.send(found.clone());
                    }
                }
            }

            if idle {
                return;
            }
        }
    }

    /// Writes the changes in order until the journal closes, and tells `lost` which rows were refused. Returns the error when the
    /// database is gone for good.
    pub async fn write_all(mut self, mut inbox: Inbox, lost: UnboundedSender<Lost>, metrics: Arc<Metrics>) -> io::Result<()> {
        let mut messages = Vec::new();
        let mut refused: HashSet<u64> = HashSet::new();
        let mut jobs = Reads::new();
        let mut files = Reads::new();

        loop {
            let patience = if jobs.0.is_empty() && files.0.is_empty() { Duration::MAX } else { Duration::ZERO };

            if timeout(patience, inbox.receive(&mut messages, BATCH, BATCH_BYTES)).await == Ok(0) {
                break;
            }

            let mut changes = Vec::new();
            let mut origins = Vec::new();
            let mut waiting = Vec::new();
            let mut checks = Vec::new();

            for message in messages.drain(..) {
                match message {
                    Message::Change { change, origin, .. } => {
                        changes.push(*change);
                        origins.push(origin);
                    }
                    Message::Flush(done, origin) => waiting.push((done, origin)),
                    Message::Check(done) => checks.push(done),
                    Message::Read(place, done) => files.add(place, done),
                    Message::Recall(cluster, wanted, done) => jobs.add((cluster, wanted), done),
                }
            }

            let started = Instant::now();

            for index in self.save(&changes).await? {
                if is_repair(origins[index]) {
                    continue;
                }

                refused.extend(origins[index]);

                for item in changes[index].items() {
                    let _ = lost.send(item);
                }
            }

            if !changes.is_empty() {
                metrics.batch.count(changes.len());
                metrics.commit.time(started.elapsed());
            }

            for (done, origin) in waiting {
                let failed = origin.is_some_and(|request| refused.remove(&request));
                let _ = done.send(!failed);
            }

            if !checks.is_empty() {
                let answers = self.answers().await;

                for done in checks {
                    let _ = done.send(answers);
                }
            }

            if let Some(part) = self.lost_part() {
                return Err(part_lost(part));
            }

            self.answer(&mut jobs, &mut files).await;
        }

        Ok(())
    }

    /// The part that another server may have by now.
    fn lost_part(&self) -> Option<Part> {
        match self {
            Self::Sqlite(_) => None,
            Self::Postgres(postgres) => postgres.lost_part(),
        }
    }

    async fn answers(&mut self) -> bool {
        match self {
            Self::Sqlite(sqlite) => block_in_place(|| sqlite.answers()),
            Self::Postgres(postgres) => timeout(CHECK, postgres.answers()).await.unwrap_or(false),
        }
    }

    /// Returns the position of the changes that the database refused.
    async fn save(&mut self, changes: &[Change]) -> io::Result<Vec<usize>> {
        let mut refused = Vec::new();
        let mut left = vec![(0, changes.len())];

        while let Some((start, end)) = left.pop() {
            let Some(error) = self.save_together(&changes[start..end]).await? else {
                continue;
            };

            if end - start <= 1 {
                tracing::error!("database: a change was refused: {error}");
                refused.push(start);

                continue;
            }

            let middle = start.midpoint(end);

            left.push((middle, end));
            left.push((start, middle));
        }

        Ok(refused)
    }

    /// Writes changes in one transaction, or returns why the database refused them.
    async fn save_together(&mut self, changes: &[Change]) -> io::Result<Option<String>> {
        if changes.is_empty() {
            return Ok(None);
        }

        let deadline = Instant::now() + PATIENCE;

        loop {
            let written = match self {
                Self::Sqlite(sqlite) => block_in_place(|| sqlite.write(changes)),
                Self::Postgres(postgres) => postgres.write(changes).await,
            };

            match written {
                Ok(()) => return Ok(None),
                Err(Failure::Refused(error)) => return Ok(Some(error)),
                Err(Failure::Passing(error)) if Instant::now() >= deadline => return Err(failed(error)),
                Err(Failure::Passing(_)) => tokio::time::sleep(PAUSE).await,
            }

            if let Self::Postgres(postgres) = self {
                postgres.recover(deadline).await?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt;
    use sha2::{Digest, Sha256};
    use synapse_core::jobs::JobQuery;
    use synapse_core::journal::{scoped, Item, Journal};
    use synapse_core::limits::Limits;
    use synapse_protocol::NewTask;
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::{mpsc, oneshot};

    use super::statement::tests::new_task;
    use super::*;

    impl Database {
        fn sqlite(&self) -> &Sqlite {
            match self {
                Self::Sqlite(sqlite) => sqlite,
                Self::Postgres(_) => panic!("the database is not SQLite"),
            }
        }
    }

    #[test]
    fn a_column_that_is_missing_or_of_another_kind_is_named() {
        let path = std::env::temp_dir().join(format!("synapse-columns-{}.db", std::process::id()));
        let sqlite = Sqlite::open(&path).unwrap();
        let read = |sql, column| sqlite.read(sql, |row| row.read::<u64>(column).map(drop)).unwrap_err();

        assert!(read("SELECT 1 AS id", "next_task").contains("next_task"));
        assert_eq!(read("SELECT 'one' AS next_task", "next_task"), "the column next_task holds a text");
        assert_eq!(read("SELECT NULL AS next_task", "next_task"), "the column next_task holds nothing");

        drop(sqlite);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_change_fails_only_its_own_request() {
        let path = std::env::temp_dir().join(format!("synapse-refused-{}.db", std::process::id()));
        let database = Database::Sqlite(Sqlite::open(&path).unwrap());
        let (journal, inbox) = Journal::open();

        let orphan = Change::Session {
            cluster: "none".into(),
            id: "session".into(),
            expires: 1,
        };
        let cluster = Change::Cluster {
            cluster: "one".into(),
            email: None,
            password: None,
            join_token: None,
        };

        let request = |change| {
            let journal = &journal;

            scoped(async move {
                journal.record(|| change);
                journal.saved().await.is_ok()
            })
        };
        let mut requests = Box::pin(async { tokio::join!(request(orphan), request(cluster), journal.saved()) });

        assert!(requests.as_mut().now_or_never().is_none());

        let writing = tokio::spawn(database.write_all(inbox, mpsc::unbounded_channel().0, Arc::default()));
        let saved = requests.await;

        assert_eq!(saved, (false, true, Ok(())));

        drop(journal);
        writing.await.unwrap().unwrap();

        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_changes_around_a_refused_one_are_saved_in_order() {
        let path = std::env::temp_dir().join(format!("synapse-halves-{}.db", std::process::id()));
        let mut database = Database::Sqlite(Sqlite::open(&path).unwrap());

        let orphan = || Change::Session {
            cluster: "none".into(),
            id: "session".into(),
            expires: 1,
        };
        let mut changes: Vec<Change> = (0..256).map(|number| named("one", format!("password {number}"))).collect();

        changes[0] = orphan();
        changes[200] = orphan();

        assert_eq!(database.save(&changes).await.unwrap(), [0, 200]);
        assert_eq!(database.save(&[]).await.unwrap(), [0; 0]);

        database
            .sqlite()
            .read("SELECT password FROM clusters", |row| {
                assert_eq!(row.read::<String>("password")?, "password 255");

                Ok(())
            })
            .unwrap();

        drop(database);
        std::fs::remove_file(path).unwrap();
    }

    fn named(cluster: &str, password: String) -> Change {
        Change::Cluster {
            cluster: cluster.into(),
            email: None,
            password: Some(password),
            join_token: None,
        }
    }

    async fn passwords(postgres: &Postgres) -> Vec<String> {
        let mut passwords = Vec::new();

        postgres
            .read("SELECT password FROM clusters WHERE password IS NOT NULL ORDER BY id", |row| {
                passwords.push(row.read("password")?);

                Ok(())
            })
            .await
            .unwrap();

        passwords
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn postgres_keeps_the_order_of_a_batch_and_refuses_only_the_bad_change() {
        let Ok(url) = std::env::var("SYNAPSE_TEST_DATABASE_URL") else {
            return;
        };

        let schema = format!("batch_{}", std::process::id());
        let separator = if url.contains('?') { '&' } else { '?' };
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls).await.unwrap();

        tokio::spawn(connection);
        client.batch_execute(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}")).await.unwrap();

        let postgres = Postgres::open(&format!("{url}{separator}options=-c%20search_path%3D{schema}"), None).await.unwrap();
        let mut database = Database::Postgres(Box::new(postgres));

        let many: Vec<Change> = (0..300).map(|number| named("one", format!("password {number}"))).collect();
        let large: Vec<Change> = (0..4).map(|number| named("two", format!("{number}{}", "x".repeat(700 << 10)))).collect();

        assert_eq!(database.save(&many).await.unwrap(), [0; 0]);
        assert_eq!(database.save(&large).await.unwrap(), [0; 0]);

        let orphan = Change::Session {
            cluster: "none".into(),
            id: "session".into(),
            expires: 1,
        };
        let mixed = [named("one", "before".into()), orphan, named("one", "after".into()), named("three", "new".into())];

        assert_eq!(database.save(&mixed).await.unwrap(), [1]);
        assert_eq!(database.save(&[named("three", "again".into())]).await.unwrap(), [0; 0]);

        let tasks: Vec<Change> = (1..=2000).map(|id| new_task("four", id, "job")).collect();

        assert_eq!(database.save(&[Change::Together(tasks)]).await.unwrap(), [0; 0]);

        let Database::Postgres(postgres) = &database else {
            panic!("the database is not PostgreSQL");
        };

        let mut saved = Vec::new();

        postgres
            .read("SELECT next_task, (SELECT count(*) FROM tasks) AS tasks FROM clusters WHERE id = 'four'", |row| {
                saved.push((row.read::<u64>("next_task")?, row.read::<u64>("tasks")?));

                Ok(())
            })
            .await
            .unwrap();

        assert_eq!(saved, [(2000, 2000)]);

        let saved = passwords(postgres).await;

        assert_eq!((saved[0].as_str(), saved[1].as_str()), ("after", "again"));
        assert!(saved[2].starts_with("3x"));

        client.batch_execute(&format!("DROP SCHEMA {schema} CASCADE")).await.unwrap();
    }

    async fn write_waiting(database: &mut Database, inbox: &mut Inbox) -> Vec<Lost> {
        let mut messages = Vec::new();

        inbox.receive(&mut messages, BATCH, BATCH_BYTES).await;

        let changes: Vec<Change> = messages
            .into_iter()
            .filter_map(|message| match message {
                Message::Change { change, .. } => Some(*change),
                Message::Flush(..) | Message::Check(_) | Message::Read(..) | Message::Recall(..) => None,
            })
            .collect();
        let refused = database.save(&changes).await.unwrap();

        refused.into_iter().flat_map(|index| changes[index].items()).collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_row_is_written_again_as_memory_has_it() {
        let path = std::env::temp_dir().join(format!("synapse-repair-{}.db", std::process::id()));
        let mut database = Database::Sqlite(Sqlite::open(&path).unwrap());
        let (journal, mut inbox) = Journal::open();
        let mut store = Store::new(Limits::default(), journal);

        let spec = NewTask {
            job_id: "job".into(),
            command: Some("true".into()),
            input_names: vec!["in.txt".into()],
            ..NewTask::default()
        };
        let (task, _) = store.create_task("one", spec, 0).unwrap();

        assert_eq!(write_waiting(&mut database, &mut inbox).await, []);

        let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON blobs BEGIN SELECT RAISE(ABORT, 'refused'); END; \
                      CREATE TRIGGER refuse_update BEFORE UPDATE ON tasks BEGIN SELECT RAISE(ABORT, 'refused'); END;";

        database.sqlite().execute(refuse);
        store.put_input("one", task, "in.txt".into(), "input".into()).unwrap();
        store.get_mut("one").unwrap().send_task(task).unwrap();

        let lost = write_waiting(&mut database, &mut inbox).await;

        assert_eq!(lost, [("one".to_string(), Item::Task(task)), ("one".to_string(), Item::Task(task))]);

        database.sqlite().execute("DROP TRIGGER refuse; DROP TRIGGER refuse_update;");
        store.save_again(&lost[0]);

        assert_eq!(write_waiting(&mut database, &mut inbox).await, []);

        let mut restored = Store::new(Limits::default(), Journal::default());

        database.load(EVERY, &Registry::durable(Journal::default()), &mut restored).await.unwrap();

        let cluster = restored.get("one").unwrap();

        assert_eq!(cluster.tasks[&task].status.label(), "pending");
        assert_eq!(cluster.input(task, "in.txt", None).unwrap().here().unwrap(), "input");

        drop(database);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pattern_loads_only_its_clusters() {
        let path = std::env::temp_dir().join(format!("synapse-part-{}.db", std::process::id()));
        let mut database = Database::Sqlite(Sqlite::open(&path).unwrap());
        let (journal, mut inbox) = Journal::open();
        let mut store = Store::new(Limits::default(), journal);

        for cluster in ["a1", "a2", "b1"] {
            for job in ["open", "ended"] {
                let spec = NewTask {
                    job_id: job.into(),
                    command: Some("true".into()),
                    input_names: vec!["in.txt".into()],
                    ..NewTask::default()
                };
                let (task, _) = store.create_task(cluster, spec, 0).unwrap();

                store.put_input(cluster, task, "in.txt".into(), "input".into()).unwrap();
            }

            store.put_module(cluster, "module", "module".into()).unwrap();
            store.cancel_job(cluster, "ended").unwrap();
        }

        assert_eq!(write_waiting(&mut database, &mut inbox).await, []);

        for (pattern, expected) in [("a%", vec!["a1", "a2"]), ("b%", vec!["b1"]), ("c%", vec![]), (EVERY, vec!["a1", "a2", "b1"])]
        {
            let registry = Registry::durable(Journal::default());
            let mut restored = Store::new(Limits::default(), Journal::default());

            database.load(pattern, &registry, &mut restored).await.unwrap();

            for cluster in ["a1", "a2", "b1"] {
                let there = expected.contains(&cluster);
                let jobs = restored.get(cluster).map_or(0, |cluster| cluster.job_page(&JobQuery::default()).items.len());

                assert_eq!((registry.exists(cluster), jobs), (there, if there { 2 } else { 0 }), "{pattern} {cluster}");
            }
        }

        drop(database);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_event_of_a_task_is_written_once_and_read_back() {
        let path = std::env::temp_dir().join(format!("synapse-events-{}.db", std::process::id()));
        let mut database = Database::Sqlite(Sqlite::open(&path).unwrap());
        let (journal, mut inbox) = Journal::open();
        let mut store = Store::new(Limits::default(), journal);

        let spec = NewTask {
            job_id: "job".into(),
            command: Some("true".into()),
            ..NewTask::default()
        };
        let (task, _) = store.create_task("one", spec, 0).unwrap();

        for number in 0..40 {
            let cluster = store.get_mut("one").unwrap();

            cluster.tasks.get_mut(&task).unwrap().log("note", Some(&number.to_string()));
            cluster.record_task(task);
        }

        assert_eq!(write_waiting(&mut database, &mut inbox).await, []);

        let mut restored = Store::new(Limits::default(), Journal::default());

        database.load(EVERY, &Registry::durable(Journal::default()), &mut restored).await.unwrap();

        let events = |store: &Store| {
            let detail = store.get("one").unwrap().task_detail(task).unwrap();

            detail.events.into_iter().map(|event| (event.kind, event.detail)).collect::<Vec<_>>()
        };

        assert_eq!(events(&restored), events(&store));

        database
            .sqlite()
            .read("SELECT count(*) AS events FROM task_events", |row| {
                assert_eq!(row.read::<u64>("events")?, 32);

                Ok(())
            })
            .unwrap();

        drop(database);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_deletes_files_of_its_job_alone() {
        let path = std::env::temp_dir().join(format!("synapse-pages-{}.db", std::process::id()));
        let mut database = Database::Sqlite(Sqlite::open(&path).unwrap());

        let mut changes = vec![new_task("one", 1, "large"), new_task("one", 2, "large"), new_task("one", 3, "other")];

        for task in 1..=3 {
            changes.extend((0..200).map(|number| Change::File {
                cluster: "one".into(),
                task,
                direction: "out",
                name: number.to_string(),
                bytes: "file".into(),
            }));
        }

        assert_eq!(database.save(&changes).await.unwrap(), [0; 0]);

        let count = |database: &Database, sql: &str| {
            let mut found = 0;

            database
                .sqlite()
                .read(sql, |row| {
                    found = row.read::<u64>("found")?;

                    Ok(())
                })
                .unwrap();

            found
        };
        let files = "SELECT count(*) AS found FROM blobs";
        let pages = Change::drop_job("one", "large", 400, 1600);

        assert_eq!(pages.len(), 3);

        for (page, left) in pages.iter().zip([400, 200, 200]) {
            assert_eq!(database.save(std::slice::from_ref(page)).await.unwrap(), [0; 0]);
            assert_eq!(count(&database, files), left);
        }

        assert_eq!(count(&database, "SELECT count(*) AS found FROM tasks"), 1);

        drop(database);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_tasks_of_a_finished_job_leave_the_memory_and_come_back_the_same() {
        let path = std::env::temp_dir().join(format!("synapse-away-{}.db", std::process::id()));
        let mut database = Database::Sqlite(Sqlite::open(&path).unwrap());
        let (journal, mut inbox) = Journal::open();
        let mut store = Store::new(Limits::default(), journal);

        let spec = |job: &str| NewTask {
            job_id: job.into(),
            command: Some("true".into()),
            request_key: Some(job.into()),
            ..NewTask::default()
        };

        let size = |job: &str| serde_json::to_vec(&spec(job)).unwrap().len() as u64;

        let (task, _) = store.create_task("one", spec("ended"), size("ended")).unwrap();
        let (open, _) = store.create_task("one", spec("open"), size("open")).unwrap();

        for name in ["out.txt", "output.log"] {
            let cluster = store.get_mut("one").unwrap();

            cluster.tasks.get_mut(&task).unwrap().outputs.insert(name.into(), Bytes::from(name).into());
            cluster.record_file(task, "out", name, &name.into());
        }

        store.cancel_job("one", "ended").unwrap();

        let detail = |store: &Store| {
            let cluster = store.get("one").unwrap();

            (
                serde_json::to_value(cluster.job_info("ended")).unwrap(),
                serde_json::to_value(cluster.task_detail(task)).unwrap(),
                serde_json::to_value(cluster.job_page(&JobQuery::default()).items).unwrap(),
            )
        };
        let (before, bytes) = (detail(&store), store.get("one").unwrap().bytes);

        assert_eq!(write_waiting(&mut database, &mut inbox).await, []);

        store.get_mut("one").unwrap().send_away(Duration::ZERO);

        let cluster = store.get_mut("one").unwrap();

        assert_eq!((cluster.tasks.len(), cluster.bytes), (1, bytes));
        assert!(cluster.away(&Wanted::Job("ended".into())) && cluster.away(&Wanted::Task(task)));
        assert!(!cluster.away(&Wanted::Task(open)) && !cluster.away(&Wanted::Task(open + 1)));
        assert_eq!(serde_json::to_value(cluster.job_page(&JobQuery::default()).items).unwrap(), before.2);
        assert!(store.create_task("one", spec("ended"), 100).is_err());

        let saved = database.recall("one", &Wanted::Task(task)).await.unwrap().unwrap();

        store.recall("one", saved.clone());
        store.recall("one", saved);

        assert_eq!((detail(&store), store.get("one").unwrap().bytes), (before.clone(), bytes));
        assert_eq!(store.create_task("one", spec("ended"), 100).unwrap(), (task, true));
        assert!(database.recall("one", &Wanted::Task(open + 1)).await.unwrap().is_none());

        let mut restored = Store::new(Limits::default(), Journal::default());

        database.load(EVERY, &Registry::durable(Journal::default()), &mut restored).await.unwrap();

        let cluster = restored.get("one").unwrap();

        assert_eq!((cluster.tasks.len(), cluster.jobs.away_tasks()), (1, 1));
        assert_eq!(serde_json::to_value(cluster.job_page(&JobQuery::default()).items).unwrap(), before.2);

        restored.recall("one", database.recall("one", &Wanted::Job("ended".into())).await.unwrap().unwrap());

        assert_eq!(detail(&restored), before);

        drop(database);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_file_is_read_once_for_all_who_still_wait() {
        let module = |sha: &str| Place::Module {
            cluster: "one".into(),
            sha: sha.into(),
        };
        let mut reads = Reads::<Place, Bytes>::new();
        let (gone, _) = oneshot::channel();
        let (first, _first) = oneshot::channel();
        let (second, _second) = oneshot::channel();

        reads.add(module("left"), gone);
        reads.add(module("asked"), first);
        reads.add(module("asked"), second);

        let (place, readers) = reads.take().unwrap();

        assert_eq!((place, readers.len()), (module("asked"), 2));
        assert!(reads.take().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_the_large_files_nobody_reads_yet_stay_in_the_database() {
        let path = std::env::temp_dir().join(format!("synapse-files-{}.db", std::process::id()));
        let mut database = Database::Sqlite(Sqlite::open(&path).unwrap());
        let (journal, mut inbox) = Journal::open();
        let mut store = Store::new(Limits::default(), journal);
        let large = Bytes::from(vec![b'x'; 100_000]);

        store.put_module("one", "large", large.clone()).unwrap();
        store.put_module("one", "small", "small".into()).unwrap();

        assert_eq!(write_waiting(&mut database, &mut inbox).await, []);

        let mut restored = Store::new(Limits::default(), Journal::default());

        database.load(EVERY, &Registry::durable(Journal::default()), &mut restored).await.unwrap();

        let cluster = restored.get("one").unwrap();

        assert_eq!(cluster.module("large", None), Some(Content::Saved(100_000)));
        assert_eq!(cluster.module("small", None), Some(Content::Here("small".into())));

        let place = Place::Module {
            cluster: "one".into(),
            sha: "large".into(),
        };

        assert_eq!(database.fetch(&place).await, Ok(Some(large)));

        drop(database);
        std::fs::remove_file(path).unwrap();
    }

    /// Passes the bytes on after `delay`, in order.
    async fn late(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin, delay: Duration) -> io::Result<()> {
        let (send, mut receive) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();

        let reading = async move {
            let mut buffer = vec![0; 64 << 10];

            loop {
                let read = from.read(&mut buffer).await?;

                if read == 0 || send.send((Instant::now() + delay, buffer[..read].to_vec())).is_err() {
                    return Ok(());
                }
            }
        };
        let writing = async move {
            while let Some((due, bytes)) = receive.recv().await {
                tokio::time::sleep_until(due).await;
                to.write_all(&bytes).await?;
            }

            Ok(())
        };

        tokio::try_join!(reading, writing).map(drop)
    }

    /// The address of a server that answers for `target` as if the way there and back took `delay`.
    async fn far_away(target: String, delay: Duration) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            while let Ok((near, _)) = listener.accept().await {
                let far = TcpStream::connect(&target).await.unwrap();

                near.set_nodelay(true).unwrap();
                far.set_nodelay(true).unwrap();

                let (near_in, near_out) = near.into_split();
                let (far_in, far_out) = far.into_split();

                tokio::spawn(late(near_in, far_out, delay / 2));
                tokio::spawn(late(far_in, near_out, delay / 2));
            }
        });

        port
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "measures the time to delete a job with up to 2,000 files"]
    async fn drop_time() {
        let url = std::env::var("SYNAPSE_TEST_DATABASE_URL").unwrap();
        let schema = format!("drop_{}", std::process::id());
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls).await.unwrap();

        tokio::spawn(connection);
        client.batch_execute(&format!("CREATE SCHEMA {schema}")).await.unwrap();

        let postgres = Postgres::open(&format!("{url}?options=-c%20search_path%3D{schema}"), None).await.unwrap();
        let mut database = Database::Postgres(Box::new(postgres));
        let noise: Bytes = (0..8192u32).flat_map(|block| Sha256::digest(block.to_le_bytes())).collect();

        for (task, files) in [(1, 1), (2, 100), (3, 2000)] {
            let job = format!("job {task}");

            database.save(&[new_task("one", task, &job)]).await.unwrap();

            for number in 0..files {
                let file = Change::File {
                    cluster: "one".into(),
                    task,
                    direction: "out",
                    name: number.to_string(),
                    bytes: noise.clone(),
                };

                assert_eq!(database.save(&[file]).await.unwrap(), [0; 0]);
            }

            let pages = Change::drop_job("one", &job, files, files * noise.len() as u64);
            let mut longest = Duration::ZERO;
            let position: String = client.query_one("SELECT pg_current_wal_lsn()::text", &[]).await.unwrap().get(0);
            let started = Instant::now();

            for page in &pages {
                let turn = Instant::now();

                assert_eq!(database.save(std::slice::from_ref(page)).await.unwrap(), [0; 0]);

                longest = longest.max(turn.elapsed());
            }

            let elapsed = started.elapsed();
            let sql = format!("SELECT (pg_current_wal_lsn() - '{position}'::pg_lsn)::bigint");
            let log: i64 = client.query_one(&sql, &[]).await.unwrap().get(0);

            let left: i64 = client.query_one(&format!("SELECT count(*) FROM {schema}.blobs"), &[]).await.unwrap().get(0);

            assert_eq!(left, 0);

            println!(
                "delete a job with {files} files of 256 KiB: {elapsed:?} in {} transactions, the longest {longest:?}, {} KiB of WAL",
                pages.len(),
                log >> 10
            );
        }

        client.batch_execute(&format!("DROP SCHEMA {schema} CASCADE")).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "measures the time to save a job of 2,000 tasks"]
    async fn commit_time() {
        let url = std::env::var("SYNAPSE_TEST_DATABASE_URL").unwrap();
        let config: tokio_postgres::Config = url.parse().unwrap();
        let tokio_postgres::config::Host::Tcp(host) = &config.get_hosts()[0] else {
            panic!("the database has no network address");
        };
        let target = format!("{host}:{}", config.get_ports()[0]);

        for micros in [200, 1000, 5000] {
            let port = far_away(target.clone(), Duration::from_micros(micros)).await;
            let schema = format!("time_{}_{micros}", std::process::id());
            let near = url.replacen(&target, &format!("127.0.0.1:{port}"), 1);
            let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls).await.unwrap();

            tokio::spawn(connection);
            client.batch_execute(&format!("CREATE SCHEMA {schema}")).await.unwrap();

            let postgres = Postgres::open(&format!("{near}?options=-c%20search_path%3D{schema}"), None).await.unwrap();
            let mut database = Database::Postgres(Box::new(postgres));
            let mut times = Vec::new();

            for round in 0..11 {
                let first = round * 2000 + 1;
                let job = format!("job {round}");
                let tasks = (first..first + 2000).map(|id| new_task("one", id, &job)).collect();
                let started = Instant::now();

                assert_eq!(database.save(&[Change::Together(tasks)]).await.unwrap(), [0; 0]);
                times.push(started.elapsed());
            }

            times.remove(0);
            times.sort();

            println!(
                "2,000 tasks with a delay of {:?}: median {:?}, from {:?} to {:?}",
                Duration::from_micros(micros),
                times[times.len() / 2],
                times[0],
                times[times.len() - 1]
            );

            client.batch_execute(&format!("DROP SCHEMA {schema} CASCADE")).await.unwrap();
        }
    }
}
