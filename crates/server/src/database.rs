mod postgres;
mod sqlite;
mod statement;
mod value;

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::block_in_place;
use tokio::time::Instant;

use crate::auth::{Owner, Registry};
use crate::journal::{Change, Message};
use crate::store::{SavedTask, Store};
use postgres::Postgres;
use sqlite::Sqlite;
use value::{Row, Value};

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

type Restore = fn(&dyn Row, &Registry, &mut Store);

const READS: [(&str, Restore); 9] = [
    ("SELECT cluster_id, key, revoked, seen_at, drained FROM nodes", |row, registry, _| {
        let seen = value::micros(row.get(3).time()) / 1_000_000;

        registry.restore(
            row.get(0).text(),
            row.get(1).text(),
            row.get(2).flag(),
            row.get(4).flag(),
            seen as u64,
        );
    }),
    ("SELECT id, next_task, email, password, join_token FROM clusters", |row, registry, store| {
        let text = |index| row.get(index).present().map(Value::text);

        let owner = text(2).zip(text(3)).zip(text(4)).map(|((email, password), join_token)| Owner {
            email,
            password,
            join_token,
        });

        registry.restore_cluster(row.get(0).text(), owner);
        store.restore_cluster(&row.get(0).text(), row.get(1).number());
    }),
    ("SELECT cluster_id, id, expires_at FROM sessions", |row, registry, _| {
        let expires = value::micros(row.get(2).time()) / 1_000_000;

        registry.restore_session(row.get(0).text(), row.get(1).text(), expires as u64);
    }),
    ("SELECT cluster_id, sha, data, used_at FROM modules", |row, _, store| {
        store.restore_module(&row.get(0).text(), row.get(1).text(), row.get(2).bytes(), row.get(3).time());
    }),
    ("SELECT cluster_id, node, module, valid, invalid FROM trust", |row, _, store| {
        store.restore_trust(
            &row.get(0).text(),
            row.get(1).text(),
            row.get(2).text(),
            row.get(3).number(),
            row.get(4).number(),
        );
    }),
    (
        "SELECT cluster_id, id, spec, status, attempts, node, elapsed_ms, outcome, changed_at, \
         max_attempts, retry_at, quarantined, votes, started_at, events FROM tasks",
        |row, _, store| {
            let saved = SavedTask {
                spec: row.get(2).text(),
                status: row.get(3).text(),
                attempts: row.get(4).number() as u32,
                node: row.get(5).present().map(Value::text),
                elapsed_ms: row.get(6).present().map(Value::number),
                outcome: row.get(7).present().map(Value::text),
                changed: row.get(8).time(),
                max_attempts: row.get(9).number() as u32,
                retry_at: row.get(10).present().map(Value::time),
                quarantined: row.get(11).flag(),
                votes: row.get(12).text(),
                started: row.get(13).present().map(Value::time),
                events: row.get(14).text(),
            };

            store.restore_task(&row.get(0).text(), row.get(1).number(), saved);
        },
    ),
    ("SELECT cluster_id, id, created_at FROM jobs", |row, _, store| {
        store.restore_job(&row.get(0).text(), &row.get(1).text(), row.get(2).time());
    }),
    (
        "SELECT cluster_id, id, spec, progress, created_at, changed_at FROM workflows",
        |row, _, store| {
            let (spec, progress) = (row.get(2).text(), row.get(3).text());

            store.restore_workflow(
                &row.get(0).text(),
                row.get(1).text(),
                [&spec, &progress],
                row.get(4).time(),
                row.get(5).time(),
            );
        },
    ),
    ("SELECT cluster_id, task_id, direction = 'out', name, data FROM blobs", |row, _, store| {
        store.restore_file(
            &row.get(0).text(),
            row.get(1).number(),
            row.get(2).flag(),
            row.get(3).text(),
            row.get(4).bytes(),
        );
    }),
];

fn failed(reason: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("database: {reason}"))
}

impl Database {
    pub async fn open(storage: &Storage) -> io::Result<Option<Self>> {
        Ok(match storage {
            Storage::Memory => None,
            Storage::Sqlite(path) => Some(Self::Sqlite(Sqlite::open(path)?)),
            Storage::Postgres(url) => Some(Self::Postgres(Box::new(Postgres::open(url).await?))),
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

        store.requeue_interrupted();

        Ok(())
    }

    /// Writes the changes in order until the journal closes. Returns the error when the database is gone for good.
    pub async fn write_all(mut self, mut inbox: UnboundedReceiver<Message>) -> io::Result<()> {
        let mut messages = Vec::new();
        let mut refused: HashSet<u64> = HashSet::new();

        while inbox.recv_many(&mut messages, BATCH).await > 0 {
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
    use tokio::sync::{mpsc, oneshot};

    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_change_fails_only_its_own_request() {
        let path = std::env::temp_dir().join(format!("synapse-refused-{}.db", std::process::id()));
        let database = Database::Sqlite(Sqlite::open(&path).unwrap());
        let (send, inbox) = mpsc::unbounded_channel();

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

        assert!(send.send(Message::Change(Box::new(orphan), Some(1))).is_ok());
        assert!(send.send(Message::Change(Box::new(cluster), Some(2))).is_ok());

        let answers = [Some(2), Some(1), None].map(|origin| {
            let (done, wait) = oneshot::channel();

            assert!(send.send(Message::Flush(done, origin)).is_ok());

            wait
        });

        drop(send);
        database.write_all(inbox).await.unwrap();

        let mut saved = Vec::new();

        for answer in answers {
            saved.push(answer.await.unwrap());
        }

        assert_eq!(saved, [true, false, true]);

        std::fs::remove_file(path).unwrap();
    }
}
