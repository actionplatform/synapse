use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use axum::http::StatusCode;
use sha2::{Digest, Sha256};
use synapse_core::limits::Denied;
use synapse_protocol::cluster;
use tokio::sync::Semaphore;
use tokio::time::{timeout, Instant};
use tokio_postgres::types::ToSql;
use tokio_postgres::{Client, Config, Error};

use super::postgres::{join, settings, SCHEMA};
use super::tls::Tls;
use super::{failed, Failure, PATIENCE, PAUSE};
use crate::part::Part;

const SERVERS: &str = include_str!("servers.sql");
const NOT_READ: Denied = (StatusCode::SERVICE_UNAVAILABLE, "the database does not answer, try again");
const ANSWER: Duration = Duration::from_secs(5);
/// Lookups that wait for the database at the same time.
const LOOKUPS: usize = 64;
/// Tokens whose cluster is remembered. The cluster of a token never changes.
const KNOWN: usize = 10_000;
const UPGRADING: &str = "SELECT pg_advisory_xact_lock(hashtext('synapse schema ' || coalesce(current_schema(), ''))::bigint)";
const HELD: &str = "SELECT objid::bigint AS part FROM pg_locks WHERE locktype = 'advisory' AND granted AND objsubid = 2 \
                    AND classid::bigint = hashtext('synapse part ' || coalesce(current_schema(), ''))::bigint & 4294967295 \
                    AND database = (SELECT oid FROM pg_database WHERE datname = current_database())";

/// What the servers of one database know of each other.
#[derive(Clone, Default)]
pub struct View {
    /// The address of each server that gave a sign of life, by its id.
    pub servers: HashMap<String, String>,
    /// The server that took each part last.
    pub owners: HashMap<Part, String>,
    /// The parts that somebody holds now.
    pub held: HashSet<Part>,
}

/// The connection that a server uses for what belongs to no part.
pub struct Directory {
    config: Config,
    tls: Option<Tls>,
    client: RwLock<Arc<Client>>,
    lookups: Semaphore,
    known: Mutex<HashMap<String, String>>,
}

impl Directory {
    /// Waits until no server runs alone on this state, and brings the tables up to date.
    pub async fn open(url: &str, authority: Option<&Path>) -> io::Result<Self> {
        let (config, tls) = settings(url, authority)?;
        let deadline = Instant::now() + PATIENCE;

        let mut client = loop {
            match join(&config, tls.as_ref()).await {
                Ok(client) => break client,
                Err(error) if Instant::now() >= deadline => return Err(error),
                Err(_) => tokio::time::sleep(PAUSE).await,
            }
        };

        while let Err(error) = upgrade(&mut client).await.map_err(Failure::from) {
            match error {
                Failure::Passing(_) if Instant::now() < deadline => tokio::time::sleep(PAUSE).await,
                Failure::Passing(error) | Failure::Refused(error) => return Err(failed(error)),
            }
        }

        let odd = client.query_one("SELECT count(*) AS found FROM clusters WHERE id !~ '^[0-9a-f]{64}$'", &[]).await;

        if odd.map_err(failed)?.get::<_, i64>("found") > 0 {
            return Err(failed("a cluster has an id that belongs to no part, so only one server can use this state"));
        }

        Ok(Self {
            config,
            tls,
            client: RwLock::new(Arc::new(client)),
            lookups: Semaphore::new(LOOKUPS),
            known: Mutex::default(),
        })
    }

    fn client(&self) -> Arc<Client> {
        self.client.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub async fn connect_again(&self) -> io::Result<()> {
        let client = join(&self.config, self.tls.as_ref()).await?;

        *self.client.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(client);

        Ok(())
    }

    /// A text that only the servers of this database know.
    pub async fn secret(&self) -> io::Result<String> {
        let client = self.client();
        let new = cluster::random();

        client
            .execute("INSERT INTO synapse_secret (id, secret) VALUES (1, $1) ON CONFLICT DO NOTHING", &[&new])
            .await
            .map_err(failed)?;

        Ok(client.query_one("SELECT secret FROM synapse_secret", &[]).await.map_err(failed)?.get("secret"))
    }

    /// Gives a sign of life and looks at the others.
    pub async fn look(&self, id: &str, address: &str) -> Result<View, Error> {
        let client = self.client();

        client
            .execute(
                "INSERT INTO synapse_servers (id, address, seen_at) VALUES ($1, $2, now()) \
                 ON CONFLICT (id) DO UPDATE SET seen_at = excluded.seen_at",
                &[&id, &address],
            )
            .await?;
        client.execute("DELETE FROM synapse_servers WHERE seen_at < now() - interval '1 hour'", &[]).await?;

        let mut view = View::default();

        for row in
            client.query("SELECT id, address FROM synapse_servers WHERE seen_at > now() - interval '10 seconds'", &[]).await?
        {
            view.servers.insert(row.get("id"), row.get("address"));
        }

        for row in client.query("SELECT part, server FROM synapse_parts", &[]).await? {
            if let Some(part) = Part::numbered(row.get::<_, i32>("part").into()) {
                view.owners.insert(part, row.get("server"));
            }
        }

        for row in client.query(HELD, &[]).await? {
            view.held.extend(Part::numbered(row.get("part")));
        }

        Ok(view)
    }

    /// Runs a statement whose loss does no harm.
    async fn tell(&self, sql: &str, values: &[&(dyn ToSql + Sync)]) {
        if !matches!(timeout(ANSWER, self.client().execute(sql, values)).await, Ok(Ok(_))) {
            tracing::warn!("database: the other servers were not told of a change");
        }
    }

    /// Tells the others to stop counting on this server.
    pub async fn leave(&self, id: &str) {
        self.tell("DELETE FROM synapse_servers WHERE id = $1", &[&id]).await;
    }

    /// Tells the others who answers for a part. The lock decides, and this only helps to find its holder.
    pub async fn take(&self, part: Part, id: &str) {
        let sql =
            "INSERT INTO synapse_parts (part, server) VALUES ($1, $2) ON CONFLICT (part) DO UPDATE SET server = excluded.server";

        self.tell(sql, &[&part.number(), &id]).await;
    }

    pub async fn give_up(&self, part: Part, id: &str) {
        self.tell("DELETE FROM synapse_parts WHERE part = $1 AND server = $2", &[&part.number(), &id]).await;
    }

    async fn find(&self, sql: &str, key: &str) -> Result<Option<String>, Denied> {
        let found = async {
            let _turn = self.lookups.acquire().await.ok()?;

            self.client().query_opt(sql, &[&key]).await.ok()
        };

        match timeout(ANSWER, found).await {
            Ok(Some(row)) => Ok(row.map(|row| row.get("id"))),
            _ => Err(NOT_READ),
        }
    }

    async fn find_token(&self, sql: &str, digest: &str) -> Result<Option<String>, Denied> {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner).get(digest).cloned();

        if known.is_some() {
            return Ok(known);
        }

        let found = self.find(sql, digest).await?;

        if let Some(cluster) = &found {
            let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);

            if known.len() >= KNOWN {
                known.clear();
            }

            known.insert(digest.to_string(), cluster.clone());
        }

        Ok(found)
    }

    /// The cluster of a session, which may have ended.
    pub async fn session(&self, digest: &str) -> Result<Option<String>, Denied> {
        self.find_token("SELECT cluster_id AS id FROM sessions WHERE id = $1", digest).await
    }

    /// The cluster of the key of an application, which may be revoked.
    pub async fn application(&self, digest: &str) -> Result<Option<String>, Denied> {
        self.find_token("SELECT cluster_id AS id FROM applications WHERE digest = $1", digest).await
    }

    pub async fn email(&self, email: &str) -> Result<Option<String>, Denied> {
        self.find("SELECT id FROM clusters WHERE email = $1", email).await
    }
}

/// Creates what is missing, once for each version of the tables. Other servers may be writing.
async fn upgrade(client: &mut Client) -> Result<(), Error> {
    let digest = hex::encode(Sha256::digest(format!("{SCHEMA}\n{SERVERS}")));
    let transaction = client.transaction().await?;

    transaction.batch_execute("SET LOCAL lock_timeout = '5s'").await?;
    transaction.batch_execute(UPGRADING).await?;

    let known: bool = transaction.query_one("SELECT to_regclass('synapse_schema') IS NOT NULL AS known", &[]).await?.get("known");

    if known && transaction.query_opt("SELECT digest FROM synapse_schema WHERE digest = $1", &[&digest]).await?.is_some() {
        return transaction.commit().await;
    }

    transaction.batch_execute(SCHEMA).await?;
    transaction.batch_execute(SERVERS).await?;
    transaction.execute("INSERT INTO synapse_schema (digest) VALUES ($1) ON CONFLICT DO NOTHING", &[&digest]).await?;

    transaction.commit().await
}
