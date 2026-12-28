use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::time::Duration;

use rusqlite::types::{Assign, ToSql, ValueRef};
use rusqlite::{params_from_iter, Connection, Error, ErrorCode};

use super::statement::plan;
use super::value::{micros, Row, Value};
use super::{failed, Failure};
use synapse_core::journal::Change;

/// Each one takes the file from the version of its index to the next.
const MIGRATIONS: [&str; 9] = [
    include_str!("sqlite.sql"),
    include_str!("sqlite-2.sql"),
    include_str!("sqlite-3.sql"),
    include_str!("sqlite-4.sql"),
    include_str!("sqlite-5.sql"),
    include_str!("sqlite-6.sql"),
    include_str!("sqlite-7.sql"),
    include_str!("sqlite-8.sql"),
    include_str!("sqlite-9.sql"),
];
const PATIENCE: Duration = Duration::from_secs(5);
const SETTINGS: &str = "PRAGMA locking_mode = EXCLUSIVE; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; \
                        PRAGMA foreign_keys = ON; BEGIN IMMEDIATE; COMMIT;";

/// More than the number of different statements of the server.
const PREPARED: usize = 64;

pub struct Sqlite {
    connection: Connection,
    /// The text of each statement as SQLite takes it, by the text that both databases share.
    texts: HashMap<&'static str, String>,
}

impl ToSql for Value<'_> {
    fn to_sql(&self, target: Assign) -> rusqlite::Result<()> {
        let value = match *self {
            Self::Null => ValueRef::Null,
            Self::Text(text) => ValueRef::Text(text.as_bytes()),
            Self::Number(number) => ValueRef::Integer(number),
            Self::Flag(flag) => ValueRef::Integer(flag.into()),
            Self::Time(time) => ValueRef::Integer(micros(time)),
            Self::Bytes(bytes) => ValueRef::Blob(bytes),
        };

        value.to_sql(target)
    }
}

impl Row for rusqlite::Row<'_> {
    fn find(&self, column: &str) -> Result<Value<'_>, String> {
        Ok(match self.get_ref(column).map_err(|error| format!("the column {column}: {error}"))? {
            ValueRef::Null => Value::Null,
            ValueRef::Integer(number) => Value::Number(number),
            ValueRef::Text(text) => {
                Value::Text(std::str::from_utf8(text).map_err(|error| format!("the column {column}: {error}"))?)
            }
            ValueRef::Blob(bytes) => Value::Bytes(bytes),
            ValueRef::Real(_) => return Err(format!("the column {column} holds a fraction")),
        })
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let refused = match error.sqlite_error_code() {
            Some(code) => matches!(code, ErrorCode::ConstraintViolation | ErrorCode::TooBig | ErrorCode::TypeMismatch),
            None => true,
        };

        match refused {
            true => Self::Refused(error.to_string()),
            false => Self::Passing(error.to_string()),
        }
    }
}

/// Creates the file for the user alone, because it holds the commands and files of every cluster.
fn create(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut options = OpenOptions::new();
    options.append(true).create(true);

    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

    options.open(path).map(drop)
}

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;

    connection.busy_timeout(PATIENCE)?;
    connection.execute_batch(SETTINGS)?;
    connection.set_prepared_statement_cache_capacity(PREPARED);

    Ok(connection)
}

impl Sqlite {
    /// Opens the file and keeps a second server away from it until this one ends.
    pub fn open(path: &Path) -> io::Result<Self> {
        let named = |reason: String| failed(format!("{}: {reason}", path.display()));

        create(path).map_err(|error| named(error.to_string()))?;

        let mut connection = connect(path).map_err(|error| match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => named("another server is using it".into()),
            _ => named(error.to_string()),
        })?;

        prepare(&mut connection).map_err(named)?;

        Ok(Self {
            connection,
            texts: HashMap::new(),
        })
    }

    pub fn read(&self, sql: &str, each: impl FnMut(&dyn Row) -> Result<(), String>) -> Result<(), String> {
        self.find(sql, Vec::new(), each)
    }

    pub fn find(
        &self,
        sql: &str,
        values: Vec<Value<'_>>,
        mut each: impl FnMut(&dyn Row) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut statement = self.connection.prepare(&sql.replace('$', "?")).map_err(|error| error.to_string())?;
        let mut rows = statement.query(params_from_iter(values)).map_err(|error| error.to_string())?;

        while let Some(row) = rows.next().map_err(|error| error.to_string())? {
            each(row)?;
        }

        Ok(())
    }

    pub fn answers(&self) -> bool {
        self.read("SELECT count(*) AS tables FROM sqlite_schema", |_| Ok(())).is_ok()
    }

    #[cfg(test)]
    pub fn execute(&self, sql: &str) {
        self.connection.execute_batch(sql).unwrap();
    }

    pub fn write(&mut self, changes: &[Change]) -> Result<(), Failure> {
        let transaction = self.connection.transaction()?;

        for statement in plan(changes) {
            let text = self.texts.entry(statement.sql).or_insert_with(|| statement.sql.replace('$', "?"));

            transaction.prepare_cached(text)?.execute(params_from_iter(statement.values))?;
        }

        Ok(transaction.commit()?)
    }
}

fn prepare(connection: &mut Connection) -> Result<(), String> {
    let version: isize =
        connection.query_row("PRAGMA user_version", [], |row| row.get("user_version")).map_err(|error| error.to_string())?;

    let missing =
        usize::try_from(version).ok().and_then(|version| MIGRATIONS.get(version..)).ok_or("it was written by a newer version")?;

    let migrated = connection.transaction().and_then(|transaction| {
        for migration in missing {
            transaction.execute_batch(migration)?;
        }

        transaction.commit()
    });

    migrated.map_err(|error| error.to_string())
}
