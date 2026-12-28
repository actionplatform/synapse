mod account;
mod address;
mod applications;
mod auth;
mod compression;
mod connections;
mod database;
mod digest;
mod files;
mod grpc;
mod installs;
mod jobs;
mod leases;
mod logs;
mod mail;
mod metrics;
mod nodes;
mod ready;
mod routes;
mod tasks;
mod translation;
mod worker;
mod workflows;

use std::convert::Infallible;
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use synapse_core::accounts::{write_local_key, Accounts, Nonces, Rates, Registry};
use synapse_core::journal::{repairing, Journal};
use synapse_core::limits::Uploads;
use synapse_core::state::Store;
use synapse_protocol::identity::now;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};

use database::Database;
use metrics::Metrics;
use ready::Readiness;
use translation::Translations;

pub use database::Storage;
pub use mail::{Mail, Smtp};
pub use synapse_core::limits::{Limits, MIB};

struct Shared {
    limits: Limits,
    registry: Registry,
    journal: Journal,
    uploads: Uploads,
    downloads: Uploads,
    rates: Rates,
    nonces: Nonces,
    accounts: Accounts,
    mail: Option<Mail>,
    translations: Translations,
    hosts: Vec<String>,
    store: Mutex<Store>,
    metrics: Arc<Metrics>,
    metrics_token: Option<String>,
    readiness: Readiness,
    /// Becomes true when the server stops, so that what waits for an event ends.
    stopping: watch::Sender<bool>,
}

type App = Arc<Shared>;

/// The state, for as long as one part of the server changes it.
struct Held<'a> {
    store: MutexGuard<'a, Store>,
    since: Instant,
    metrics: &'a Metrics,
}

impl Deref for Held<'_> {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.store
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.metrics.lock_hold.time(self.since.elapsed());
    }
}

/// Waits until the server stops.
async fn told(mut stopping: watch::Receiver<bool>) {
    if stopping.wait_for(|stopping| *stopping).await.is_err() {
        std::future::pending().await
    }
}

impl Shared {
    fn lock(&self) -> Held<'_> {
        let asked = Instant::now();
        let store = self.store.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        self.metrics.lock_wait.time(asked.elapsed());

        Held {
            store,
            since: Instant::now(),
            metrics: &self.metrics,
        }
    }

    fn stopping(&self) -> bool {
        *self.stopping.borrow()
    }

    async fn stopped(&self) {
        told(self.stopping.subscribe()).await;
    }

    /// Waits for an event, until a time or the stop of the server.
    async fn wait_until(&self, deadline: Instant, event: impl Future<Output = ()>) {
        tokio::select! {
            () = event => {}
            () = tokio::time::sleep_until(deadline.into()) => {}
            () = self.stopped() => {}
        }
    }
}

#[derive(Default)]
pub struct Options {
    /// The file of node keys when the state is in memory. A new SQLite file starts with its keys.
    pub registry: Option<PathBuf>,
    pub storage: Storage,
    /// The certificates that the PostgreSQL server may have. With them the connection always uses TLS.
    pub database_ca: Option<PathBuf>,
    /// The id of a cluster that existed before the owners, accepted even when the state does not know it.
    pub cluster: Option<String>,
    /// The names agents reach the server by. Empty to trust the name in each request.
    pub hosts: Vec<String>,
    pub limits: Limits,
    /// How the owners receive the link that sets a new password.
    pub mail: Option<Mail>,
    /// The folder for the key that lets `synapse reset-password` run on this machine.
    pub local_keys: Option<PathBuf>,
    /// What `GET /metrics` asks for. Without it nobody reads the metrics.
    pub metrics_token: Option<String>,
}

/// The file with the key of the server on this port.
pub fn local_key_file(folder: &std::path::Path, port: u16) -> PathBuf {
    folder.join(format!("server-{port}.key"))
}

pub async fn serve(bind: &str, options: Options) -> std::io::Result<()> {
    let listener = TcpListener::bind(bind).await?;
    tracing::info!("synapse server listening on {}", listener.local_addr()?);

    let (stop, stopped) = oneshot::channel();

    tokio::spawn(async move {
        terminated().await;
        let _ = stop.send(());
    });

    serve_until(listener, options, stopped).await
}

#[cfg(unix)]
async fn terminated() {
    use tokio::signal::unix::{signal, SignalKind};

    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => {
            terminate.recv().await;
        }
        Err(_) => std::future::pending().await,
    }
}

#[cfg(not(unix))]
async fn terminated() {
    std::future::pending().await
}

/// Serves until `stop` receives a message, then lets the open requests end and waits for the last changes to be saved.
pub async fn serve_until(listener: TcpListener, options: Options, stop: oneshot::Receiver<()>) -> std::io::Result<()> {
    let (lost, mut refused) = mpsc::unbounded_channel();
    let database = Database::open(&options.storage, options.database_ca.as_deref()).await?;

    let metrics = Arc::new(Metrics::default());

    let (journal, registry, store, writer) = match database {
        Some(mut database) => {
            let (journal, inbox) = Journal::open();
            let registry = Registry::durable(journal.clone());
            let mut store = Store::new(options.limits.clone(), journal.clone());

            database.load(&registry, &mut store).await?;

            if let Storage::Sqlite(_) = &options.storage {
                registry.import(options.registry)?;
            }

            (journal, registry, store, Some(tokio::spawn(database.write_all(inbox, lost, metrics.clone()))))
        }
        None => {
            let journal = Journal::default();
            let store = Store::new(options.limits.clone(), journal.clone());

            (journal, Registry::load(options.registry)?, store, None)
        }
    };

    if let Some(cluster) = &options.cluster {
        registry.keep(cluster).await?;
    }

    match &options.storage {
        Storage::Memory => tracing::info!("state is kept in memory"),
        Storage::Sqlite(path) => tracing::info!("state is kept in {}", path.display()),
        Storage::Postgres(_) => tracing::info!("state is kept in PostgreSQL"),
    }

    let port = listener.local_addr()?.port();
    let local_key = options.local_keys.and_then(|folder| write_local_key(&local_key_file(&folder, port)));

    let shared: App = Arc::new(Shared {
        registry,
        journal: journal.clone(),
        uploads: Uploads::default(),
        downloads: Uploads::default(),
        rates: Rates::new(&options.limits),
        nonces: Nonces::default(),
        accounts: Accounts::new(local_key),
        mail: options.mail,
        translations: Translations::default(),
        hosts: options.hosts.iter().map(|host| host.to_ascii_lowercase()).collect(),
        store: Mutex::new(store),
        limits: options.limits,
        metrics,
        metrics_token: options.metrics_token,
        readiness: Readiness::default(),
        stopping: watch::Sender::default(),
    });

    let connections = shared.limits.connections;

    let writing = async {
        match writer {
            Some(writer) => writer.await.unwrap_or_else(|error| Err(std::io::Error::other(error))),
            None => std::future::pending().await,
        }
    };

    let cleaned = shared.clone();

    let mut reaper = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;

            let started = Instant::now();
            let clusters = cleaned.lock().cluster_ids();

            for cluster in clusters {
                cleaned.lock().reap_cluster(&cluster);
                tokio::task::yield_now().await;
            }

            cleaned.metrics.reap.time(started.elapsed());
            cleaned.rates.forget_full();
            cleaned.accounts.forget_old();
            cleaned.nonces.forget_expired(now());
        }
    });

    let repaired = shared.clone();

    let repairs = tokio::spawn(async move {
        while let Some(item) = refused.recv().await {
            repairing(|| repaired.lock().save_again(&item));
        }
    });

    let stopping = shared.stopping.clone();

    let stopped = async {
        if stop.await.is_ok() {
            stopping.send_replace(true);
        }

        std::future::pending::<Infallible>().await
    };

    let ending = shared.stopping.subscribe();
    let app = routes::router(shared);

    let ended = tokio::select! {
        () = connections::serve(listener, app, connections, ending) => {
            let _ = journal.saved().await;

            Ok(())
        }
        written = writing => written,
        reaped = &mut reaper => reaped.map_err(std::io::Error::other),
        never = stopped => match never {},
    };

    reaper.abort();
    repairs.abort();

    ended
}
