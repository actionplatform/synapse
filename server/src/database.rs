mod postgres;
mod sqlite;
mod statement;
mod tls;
mod value;

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use synapse_core::accounts::{Application, Owner, Registry};
use synapse_core::journal::{Change, Inbox, Message};
use synapse_core::nodes::Rules;
use synapse_core::state::{SavedTask, Store};
use synapse_protocol::NodeLimits;
use tokio::task::block_in_place;
use tokio::time::Instant;

use postgres::Postgres;
use sqlite::Sqlite;
use value::Row;

const BATCH: usize = 256;
const PATIENCE: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(500);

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

type Restore = fn(&dyn Row, &Registry, &mut Store) -> Result<(), String>;

const READS: [(&str, Restore); 10] = [
    ("SELECT cluster_id, key, revoked, seen_at, drained, limits, installs FROM nodes", |row, registry, _| {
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
    ("SELECT id, next_task, email, password, join_token FROM clusters", |row, registry, store| {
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
    ("SELECT cluster_id, id, expires_at FROM sessions", |row, registry, _| {
        registry.restore_session(row.read("cluster_id")?, row.read("id")?, seconds(row.read("expires_at")?));

        Ok(())
    }),
    ("SELECT cluster_id, name, digest, rules, created_at, day, spent_ms FROM applications", |row, _, store| {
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
    ("SELECT cluster_id, sha, data, used_at FROM modules", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;

        store.restore_module(&cluster, row.read("sha")?, row.read("data")?, row.read("used_at")?);

        Ok(())
    }),
    ("SELECT cluster_id, node, module, valid, invalid FROM trust", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;

        store.restore_trust(&cluster, row.read("node")?, row.read("module")?, row.read("valid")?, row.read("invalid")?);

        Ok(())
    }),
    (
        "SELECT cluster_id, id, spec, status, attempts, node, elapsed_ms, outcome, changed_at, \
         max_attempts, retry_at, quarantined, votes, started_at, events, losses, lease FROM tasks",
        |row, _, store| {
            let cluster: String = row.read("cluster_id")?;

            let saved = SavedTask {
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
            };

            store.restore_task(&cluster, row.read("id")?, saved);

            Ok(())
        },
    ),
    ("SELECT cluster_id, id, created_at FROM jobs", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;
        let job: String = row.read("id")?;

        store.restore_job(&cluster, &job, row.read("created_at")?);

        Ok(())
    }),
    ("SELECT cluster_id, id, spec, progress, created_at, changed_at FROM workflows", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;
        let spec: String = row.read("spec")?;
        let progress: String = row.read("progress")?;

        store.restore_workflow(&cluster, row.read("id")?, [&spec, &progress], row.read("created_at")?, row.read("changed_at")?);

        Ok(())
    }),
    ("SELECT cluster_id, task_id, direction, name, data FROM blobs", |row, _, store| {
        let cluster: String = row.read("cluster_id")?;
        let direction: String = row.read("direction")?;

        store.restore_file(&cluster, row.read("task_id")?, direction == "out", row.read("name")?, row.read("data")?);

        Ok(())
    }),
];

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

fn failed(reason: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("database: {reason}"))
}

impl Database {
    pub async fn open(storage: &Storage, authority: Option<&Path>) -> io::Result<Option<Self>> {
        Ok(match storage {
            Storage::Memory => None,
            Storage::Sqlite(path) => Some(Self::Sqlite(Sqlite::open(path)?)),
            Storage::Postgres(url) => Some(Self::Postgres(Box::new(Postgres::open(url, authority).await?))),
        })
    }

    pub async fn load(&mut self, registry: &Registry, store: &mut Store) -> io::Result<()> {
        for (sql, restore) in READS {
            match self {
                Self::Sqlite(sqlite) => sqlite.read(sql, |row| restore(row, registry, store)).map_err(failed)?,
                Self::Postgres(postgres) => {
                    postgres.read(sql, |row| restore(row, registry, store)).await.map_err(failed)?;
                }
            }
        }

        store.resume(|cluster, key| registry.admitted(cluster, key));

        Ok(())
    }

    /// Writes the changes in order until the journal closes. Returns the error when the database is gone for good.
    pub async fn write_all(mut self, mut inbox: Inbox) -> io::Result<()> {
        let mut messages = Vec::new();
        let mut refused: HashSet<u64> = HashSet::new();

        while inbox.receive(&mut messages, BATCH).await > 0 {
            let mut changes = Vec::new();
            let mut origins = Vec::new();
            let mut waiting = Vec::new();

            for message in messages.drain(..) {
                match message {
                    Message::Change(change, origin) => {
                        changes.push(*change);
                        origins.push(origin);
                    }
                    Message::Flush(done, origin) => waiting.push((done, origin)),
                }
            }

            for index in self.save(&changes).await? {
                refused.extend(origins[index]);
            }

            for (done, origin) in waiting {
                let failed = origin.is_some_and(|request| refused.remove(&request));
                let _ = done.send(!failed);
            }
        }

        Ok(())
    }

    /// Returns the position of the changes that the database refused.
    async fn save(&mut self, changes: &[Change]) -> io::Result<Vec<usize>> {
        if changes.is_empty() || self.save_together(changes).await? {
            return Ok(Vec::new());
        }

        let mut refused = Vec::new();

        for (index, change) in changes.chunks(1).enumerate() {
            if !self.save_together(change).await? {
                refused.push(index);
            }
        }

        Ok(refused)
    }

    async fn save_together(&mut self, changes: &[Change]) -> io::Result<bool> {
        let deadline = Instant::now() + PATIENCE;

        loop {
            let written = match self {
                Self::Sqlite(sqlite) => block_in_place(|| sqlite.write(changes)),
                Self::Postgres(postgres) => postgres.write(changes).await,
            };

            match written {
                Ok(()) => return Ok(true),
                Err(Failure::Refused(error)) => {
                    eprintln!("database: a change was refused: {error}");

                    return Ok(false);
                }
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
    use synapse_core::journal::{scoped, Journal};

    use super::*;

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

        let writing = tokio::spawn(database.write_all(inbox));
        let saved = requests.await;

        assert_eq!(saved, (false, true, Ok(())));

        drop(journal);
        writing.await.unwrap().unwrap();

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
            .read("SELECT password FROM clusters ORDER BY id", |row| {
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

        let Database::Postgres(postgres) = &database else {
            panic!("the database is not PostgreSQL");
        };

        let saved = passwords(postgres).await;

        assert_eq!((saved[0].as_str(), saved[1].as_str()), ("after", "again"));
        assert!(saved[2].starts_with("3x"));

        client.batch_execute(&format!("DROP SCHEMA {schema} CASCADE")).await.unwrap();
    }
}
