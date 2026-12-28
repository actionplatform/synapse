use std::error::Error as Reason;
use std::io;
use std::pin::pin;
use std::time::Duration;

use bytes::BytesMut;
use futures_util::TryStreamExt;
use tokio::time::Instant;
use tokio_postgres::types::{to_sql_checked, FromSql, IsNull, ToSql, Type};
use tokio_postgres::{Client, Config, Error, NoTls};

use super::statement::statements;
use super::value::{Row, Value};
use super::{failed, Failure, PATIENCE, PAUSE};
use synapse_core::journal::Change;

const SCHEMA: &str = include_str!("postgres.sql");
const LOCK: &str = "SELECT pg_try_advisory_lock(hashtext('synapse ' || coalesce(current_schema(), ''))::bigint) AS held";
const PASSING: [&str; 7] = ["08", "25", "40", "53", "55", "57", "58"];

pub struct Postgres {
    config: Config,
    client: Client,
    generation: i64,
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
                Ok(row) if row.get("held") => return Ok(client),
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

impl Postgres {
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
            generation: row.get("generation"),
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
        let transaction = self.client.transaction().await?;

        for statement in changes.iter().flat_map(Change::parts).flat_map(statements) {
            let values: Vec<&(dyn ToSql + Sync)> = statement.values.iter().map(|value| value as _).collect();

            transaction.execute(statement.sql, &values).await?;
        }

        Ok(transaction.commit().await?)
    }

    pub async fn recover(&mut self, deadline: Instant) -> io::Result<()> {
        if !self.client.is_closed() {
            return Ok(());
        }

        self.client = claim(&self.config, deadline).await?;

        let row = self.client.query_one("SELECT generation FROM synapse_server", &[]).await.map_err(failed)?;

        if row.get::<_, i64>("generation") != self.generation {
            return Err(failed("another server took over the state"));
        }

        Ok(())
    }
}
