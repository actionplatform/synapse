use std::collections::{HashMap, VecDeque};
use std::error::Error as Reason;
use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::{pin, Pin};
use std::time::Duration;

use bytes::BytesMut;
use futures_util::future::{maybe_done, MaybeDone};
use futures_util::{FutureExt, TryStreamExt};
use tokio::time::Instant;
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::TlsStream;
use tokio_postgres::types::{to_sql_checked, FromSql, IsNull, ToSql, Type};
use tokio_postgres::{Client, Config, Connection, Error, NoTls, Socket, Statement as Prepared, Transaction};

use super::statement::{statements, Statement};
use super::tls::Tls;
use super::value::{Row, Value};
use super::{failed, Failure, PATIENCE, PAUSE};
use synapse_core::journal::Change;

const SCHEMA: &str = include_str!("postgres.sql");
const LOCK: &str = "SELECT pg_try_advisory_lock(hashtext('synapse ' || coalesce(current_schema(), ''))::bigint) AS held";
const PASSING: [&str; 7] = ["08", "25", "40", "53", "55", "57", "58"];
/// What is sent at most before the first answer is read, so a batch of large files is not in memory twice.
const AHEAD: usize = 64;
const AHEAD_BYTES: usize = 1 << 20;

pub struct Postgres {
    config: Config,
    tls: Option<Tls>,
    client: Client,
    generation: i64,
    /// The statements this connection knows, by their text.
    prepared: HashMap<&'static str, Prepared>,
}

impl ToSql for Value<'_> {
    fn to_sql(&self, kind: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Reason + Sync + Send>> {
        match self {
            Self::Null => Ok(IsNull::Yes),
            Self::Text(text) => text.to_sql(kind, out),
            Self::Number(number) if *kind == Type::INT4 => i32::try_from(*number)?.to_sql(kind, out),
            Self::Number(number) => number.to_sql(kind, out),
            Self::Flag(flag) => flag.to_sql(kind, out),
            Self::Time(time) => time.to_sql(kind, out),
            Self::Bytes(bytes) => bytes.to_sql(kind, out),
        }
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

impl<'a> FromSql<'a> for Value<'a> {
    fn from_sql(kind: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Reason + Sync + Send>> {
        Ok(match *kind {
            Type::BOOL => Self::Flag(bool::from_sql(kind, raw)?),
            Type::INT4 => Self::Number(i32::from_sql(kind, raw)?.into()),
            Type::INT8 => Self::Number(i64::from_sql(kind, raw)?),
            Type::TIMESTAMPTZ => Self::Time(FromSql::from_sql(kind, raw)?),
            Type::BYTEA => Self::Bytes(raw),
            _ => Self::Text(std::str::from_utf8(raw)?),
        })
    }

    fn from_sql_null(_: &Type) -> Result<Self, Box<dyn Reason + Sync + Send>> {
        Ok(Self::Null)
    }

    fn accepts(kind: &Type) -> bool {
        [Type::BOOL, Type::INT4, Type::INT8, Type::TIMESTAMPTZ, Type::BYTEA, Type::TEXT, Type::JSON].contains(kind)
    }
}

impl Row for tokio_postgres::Row {
    fn find(&self, column: &str) -> Result<Value<'_>, String> {
        self.try_get(column).map_err(|error| format!("the column {column}: {error}"))
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let passing = error.code().is_none_or(|state| PASSING.iter().any(|class| state.code().starts_with(class)));

        match passing {
            true => Self::Passing(error.to_string()),
            false => Self::Refused(error.to_string()),
        }
    }
}

/// Keeps the connection going beside its client.
fn driven<T>((client, connection): (Client, Connection<Socket, T>)) -> Client
where
    T: TlsStream + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let _ = connection.await;
    });

    client
}

async fn connect(config: &Config, tls: Option<&Tls>) -> Result<Client, Error> {
    match tls {
        Some(tls) => config.connect(tls.clone()).await.map(driven),
        None => config.connect(NoTls).await.map(driven),
    }
}

/// Connects and takes the lock that keeps a second server away from the same state.
async fn claim(config: &Config, tls: Option<&Tls>, deadline: Instant) -> io::Result<Client> {
    loop {
        let reason = match connect(config, tls).await {
            Ok(client) => match client.query_one(LOCK, &[]).await {
                Ok(row) if row.get("held") => return Ok(client),
                Ok(_) => "another server is using it".to_string(),
                Err(error) => error.to_string(),
            },
            Err(error) => error.source().map_or_else(|| error.to_string(), |source| format!("{error}: {source}")),
        };

        if Instant::now() >= deadline {
            return Err(failed(reason));
        }

        tokio::time::sleep(PAUSE).await;
    }
}

async fn execute(transaction: &Transaction<'_>, prepared: &Prepared, values: &[Value<'_>]) -> Result<u64, Error> {
    let values: Vec<&(dyn ToSql + Sync)> = values.iter().map(|value| value as _).collect();

    transaction.execute(prepared, &values).await
}

async fn finish(mut answer: Pin<Box<MaybeDone<impl Future<Output = Result<u64, Error>>>>>) -> Result<(), Error> {
    answer.as_mut().await;

    answer.as_mut().take_output().map_or(Ok(()), |written| written.map(drop))
}

/// Runs the statements in order without waiting for each answer, and returns the first error. The driver sends a prepared
/// statement when its future is polled for the first time.
async fn execute_all(
    transaction: &Transaction<'_>,
    prepared: &HashMap<&'static str, Prepared>,
    statements: &[Statement<'_>],
) -> Result<(), Error> {
    let mut sent = VecDeque::new();
    let mut bytes = 0;

    for statement in statements {
        let size = statement.size();

        while sent.len() >= AHEAD || (bytes + size > AHEAD_BYTES && !sent.is_empty()) {
            let Some((answer, size)) = sent.pop_front() else {
                break;
            };

            finish(answer).await?;
            bytes -= size;
        }

        let mut answer = Box::pin(maybe_done(execute(transaction, &prepared[statement.sql], &statement.values)));
        let _ = answer.as_mut().now_or_never();

        sent.push_back((answer, size));
        bytes += size;
    }

    for (answer, _) in sent {
        finish(answer).await?;
    }

    Ok(())
}

impl Postgres {
    /// Uses TLS when the address has `sslmode=require` or `authority` names the certificates to trust.
    pub async fn open(url: &str, authority: Option<&Path>) -> io::Result<Self> {
        let mut config: Config = url.parse().map_err(|_| failed("DATABASE_URL is not a valid PostgreSQL address"))?;

        config
            .application_name("synapse")
            .connect_timeout(Duration::from_secs(5))
            .tcp_user_timeout(Duration::from_secs(30))
            .keepalives_idle(Duration::from_secs(30));

        if authority.is_some() {
            config.ssl_mode(SslMode::Require);
        }

        let tls = match config.get_ssl_mode() {
            SslMode::Require => Some(Tls::new(authority).map_err(failed)?),
            _ => None,
        };

        let client = claim(&config, tls.as_ref(), Instant::now() + PATIENCE).await?;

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
            tls,
            client,
            generation: row.get("generation"),
            prepared: HashMap::new(),
        })
    }

    pub async fn read(&self, sql: &str, mut each: impl FnMut(&dyn Row) -> Result<(), String>) -> Result<(), String> {
        let rows = self.client.query_raw(sql, [0i32; 0]).await.map_err(|error| error.to_string())?;
        let mut rows = pin!(rows);

        while let Some(row) = rows.try_next().await.map_err(|error| error.to_string())? {
            each(&row)?;
        }

        Ok(())
    }

    pub async fn write(&mut self, changes: &[Change]) -> Result<(), Failure> {
        let written = self.send(changes).await;

        if written.is_err() {
            self.prepared.clear();
        }

        written
    }

    async fn send(&mut self, changes: &[Change]) -> Result<(), Failure> {
        let statements: Vec<Statement> = changes.iter().flat_map(Change::parts).flat_map(statements).collect();

        for statement in &statements {
            if !self.prepared.contains_key(statement.sql) {
                self.prepared.insert(statement.sql, self.client.prepare(statement.sql).await?);
            }
        }

        let transaction = self.client.transaction().await?;

        execute_all(&transaction, &self.prepared, &statements).await?;

        Ok(transaction.commit().await?)
    }

    pub async fn recover(&mut self, deadline: Instant) -> io::Result<()> {
        if !self.client.is_closed() {
            return Ok(());
        }

        self.client = claim(&self.config, self.tls.as_ref(), deadline).await?;
        self.prepared.clear();

        let row = self.client.query_one("SELECT generation FROM synapse_server", &[]).await.map_err(failed)?;

        if row.get::<_, i64>("generation") != self.generation {
            return Err(failed("another server took over the state"));
        }

        Ok(())
    }
}
