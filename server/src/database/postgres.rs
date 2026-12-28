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

use super::statement::{plan, Statement, NEW_TASK};
use super::tls::Tls;
use super::value::{Row, Value};
use super::{failed, part_lost, Failure, PATIENCE, PAUSE};
use crate::part::Part;
use synapse_core::journal::Change;

pub const SCHEMA: &str = include_str!("postgres.sql");
const LOCK: &str = "SELECT pg_try_advisory_lock(hashtext('synapse ' || coalesce(current_schema(), ''))::bigint) AS held";
/// Many servers may hold this one together, and none of them while a server holds it alone.
const JOIN: &str = "SELECT pg_try_advisory_lock_shared(hashtext('synapse ' || coalesce(current_schema(), ''))::bigint) AS held";
const PART: &str = "SELECT pg_try_advisory_lock(hashtext('synapse part ' || coalesce(current_schema(), '')), $1) AS held";
/// PostgreSQL ends the session of a machine that disappeared after half a minute, and with it its locks.
const PRESENCE: &str = "SET tcp_keepalives_idle = 10; SET tcp_keepalives_interval = 5; SET tcp_keepalives_count = 4; \
                        SET tcp_user_timeout = 30000";
const NEXT_GENERATION: &str = "INSERT INTO synapse_server (id, generation) VALUES (1, 1) \
                               ON CONFLICT (id) DO UPDATE SET generation = synapse_server.generation + 1 RETURNING generation";
const PASSING: [&str; 7] = ["08", "25", "40", "53", "55", "57", "58"];
/// What is sent at most before the first answer is read, so a batch of large files is not in memory twice.
const AHEAD: usize = 64;
const AHEAD_BYTES: usize = 1 << 20;
const NEW_TASKS: &str = "INSERT INTO tasks (cluster_id, id, job_id, spec, status, changed_at, max_attempts, events) \
                         SELECT * FROM unnest($1::text[], $2::bigint[], $3::text[], $4::json[], $5::text[], \
                         $6::timestamptz[], $7::integer[], $8::text[]) ON CONFLICT DO NOTHING";
const ROWS: usize = 1000;

#[derive(Debug)]
enum Parameter<'a> {
    One(Value<'a>),
    /// The values of one column, a row each.
    Many(Vec<Value<'a>>),
}

/// A statement as PostgreSQL takes it.
struct Order<'a> {
    sql: &'static str,
    parameters: Vec<Parameter<'a>>,
    rows: usize,
    size: usize,
}

pub struct Postgres {
    config: Config,
    tls: Option<Tls>,
    client: Client,
    generation: i64,
    /// The part that this connection holds, or nothing for a server that runs alone.
    part: Option<Part>,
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

impl ToSql for Parameter<'_> {
    fn to_sql(&self, kind: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Reason + Sync + Send>> {
        match self {
            Self::One(value) => value.to_sql(kind, out),
            Self::Many(values) => values.to_sql(kind, out),
        }
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

impl<'a> Order<'a> {
    fn new(statement: Statement<'a>) -> Self {
        let size = statement.size();

        let (sql, parameters) = match statement.sql {
            NEW_TASK => (NEW_TASKS, statement.values.into_iter().map(|value| Parameter::Many(vec![value])).collect()),
            sql => (sql, statement.values.into_iter().map(Parameter::One).collect()),
        };

        Self {
            sql,
            parameters,
            rows: 1,
            size,
        }
    }

    fn takes(&self, statement: &Statement) -> bool {
        self.sql == NEW_TASKS && statement.sql == NEW_TASK && self.rows < ROWS && self.size + statement.size() <= AHEAD_BYTES
    }

    fn add(&mut self, statement: Statement<'a>) {
        self.rows += 1;
        self.size += statement.size();

        for (parameter, value) in self.parameters.iter_mut().zip(statement.values) {
            if let Parameter::Many(values) = parameter {
                values.push(value);
            }
        }
    }
}

/// Joins the new tasks that follow each other.
fn orders(statements: Vec<Statement<'_>>) -> Vec<Order<'_>> {
    let mut orders: Vec<Order> = Vec::new();

    for statement in statements {
        match orders.last_mut().filter(|order| order.takes(&statement)) {
            Some(order) => order.add(statement),
            None => orders.push(Order::new(statement)),
        }
    }

    orders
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

/// The address with what the server sets for each connection. It uses TLS when the address has `sslmode=require` or `authority`
/// names the certificates to trust.
pub fn settings(url: &str, authority: Option<&Path>) -> io::Result<(Config, Option<Tls>)> {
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

    Ok((config, tls))
}

/// Connects beside other servers, unless one runs alone.
pub async fn join(config: &Config, tls: Option<&Tls>) -> io::Result<Client> {
    let client = connect(config, tls).await.map_err(failed)?;

    if client.batch_execute(PRESENCE).await.is_err() {
        tracing::warn!("database: a server that disappears may keep its clusters for long");
    }

    if !client.query_one(JOIN, &[]).await.map_err(failed)?.get::<_, bool>("held") {
        return Err(failed("another server is using it alone"));
    }

    Ok(client)
}

async fn execute(transaction: &Transaction<'_>, prepared: &Prepared, values: &[Parameter<'_>]) -> Result<u64, Error> {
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
    orders: &[Order<'_>],
) -> Result<(), Error> {
    let mut sent = VecDeque::new();
    let mut bytes = 0;

    for order in orders {
        let size = order.size;

        while sent.len() >= AHEAD || (bytes + size > AHEAD_BYTES && !sent.is_empty()) {
            let Some((answer, size)) = sent.pop_front() else {
                break;
            };

            finish(answer).await?;
            bytes -= size;
        }

        let mut answer = Box::pin(maybe_done(execute(transaction, &prepared[order.sql], &order.parameters)));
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
    pub async fn open(url: &str, authority: Option<&Path>) -> io::Result<Self> {
        let (config, tls) = settings(url, authority)?;
        let client = claim(&config, tls.as_ref(), Instant::now() + PATIENCE).await?;

        client.batch_execute(SCHEMA).await.map_err(failed)?;

        Self::new((config, tls), client, None).await
    }

    /// Takes a part, or nothing when another server has it. The tables must be there.
    pub async fn open_part(url: &str, authority: Option<&Path>, part: Part) -> io::Result<Option<Self>> {
        let (config, tls) = settings(url, authority)?;
        let client = join(&config, tls.as_ref()).await?;

        if !client.query_one(PART, &[&part.number()]).await.map_err(failed)?.get::<_, bool>("held") {
            return Ok(None);
        }

        Self::new((config, tls), client, Some(part)).await.map(Some)
    }

    /// Tells a server that lost its connection that it is not alone any more.
    async fn new((config, tls): (Config, Option<Tls>), client: Client, part: Option<Part>) -> io::Result<Self> {
        let row = client.query_one(NEXT_GENERATION, &[]).await.map_err(failed)?;

        Ok(Self {
            config,
            tls,
            client,
            generation: row.get("generation"),
            part,
            prepared: HashMap::new(),
        })
    }

    #[cfg(test)]
    pub async fn read(&self, sql: &str, each: impl FnMut(&dyn Row) -> Result<(), String>) -> Result<(), String> {
        self.find(sql, Vec::new(), each).await
    }

    pub async fn find(
        &self,
        sql: &str,
        values: Vec<Value<'_>>,
        mut each: impl FnMut(&dyn Row) -> Result<(), String>,
    ) -> Result<(), String> {
        let rows = self.client.query_raw(sql, values).await.map_err(|error| error.to_string())?;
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
        let orders = orders(plan(changes));

        for order in &orders {
            if !self.prepared.contains_key(order.sql) {
                self.prepared.insert(order.sql, self.client.prepare(order.sql).await?);
            }
        }

        let transaction = self.client.transaction().await?;

        execute_all(&transaction, &self.prepared, &orders).await?;

        Ok(transaction.commit().await?)
    }

    pub fn lost_part(&self) -> Option<Part> {
        self.part.filter(|_| self.client.is_closed())
    }

    pub async fn recover(&mut self, deadline: Instant) -> io::Result<()> {
        if !self.client.is_closed() {
            return Ok(());
        }

        if let Some(part) = self.part {
            return Err(part_lost(part));
        }

        let client = claim(&self.config, self.tls.as_ref(), deadline).await?;
        let row = client.query_one("SELECT generation FROM synapse_server", &[]).await.map_err(failed)?;

        if row.get::<_, i64>("generation") != self.generation {
            return Err(failed("another server took over the state"));
        }

        self.client = client;
        self.prepared.clear();

        Ok(())
    }

    /// Whether the database answers. A connection that ended is opened again, once.
    pub async fn answers(&mut self) -> bool {
        self.recover(Instant::now()).await.is_ok() && self.client.simple_query("SELECT 1").await.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::super::statement::tests::new_task;
    use super::*;

    fn rows(changes: &[Change]) -> Vec<usize> {
        orders(plan(changes)).iter().map(|order| order.rows).collect()
    }

    #[test]
    fn a_job_of_two_thousand_tasks_takes_four_statements() {
        let tasks = Change::Together((1..=2000).map(|id| new_task("one", id, "job")).collect());

        assert_eq!(rows(&[tasks]), [1, 1, 1000, 1000]);
    }

    #[test]
    fn large_tasks_and_other_changes_end_a_group() {
        let large = |id| match new_task("one", id, "job") {
            Change::NewTask {
                cluster,
                id,
                job,
                status,
                max_attempts,
                changed,
                events,
                ..
            } => Change::NewTask {
                cluster,
                id,
                job,
                spec: "x".repeat(400 << 10),
                status,
                max_attempts,
                changed,
                events,
            },
            change => change,
        };
        let drop = Change::DropSession {
            id: "session".into(),
        };

        assert_eq!(rows(&[large(1), large(2), large(3), drop, large(4)]), [1, 1, 2, 1, 1, 1]);
    }
}
