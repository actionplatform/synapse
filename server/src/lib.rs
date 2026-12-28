mod account;
mod address;
mod applications;
mod auth;
mod clusters;
mod compression;
mod connections;
mod database;
mod digest;
mod engine;
mod files;
mod grpc;
mod history;
mod installs;
mod jobs;
mod leases;
mod logs;
mod mail;
mod metrics;
mod nodes;
mod part;
mod peers;
mod ready;
mod routes;
mod tasks;
mod translation;
mod worker;
mod workflows;

use std::convert::Infallible;
use std::future::Future;
use std::mem::take;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use axum::http::StatusCode;
use synapse_core::accounts::{write_local_key, Accounts, Newcomers, Nonces, Rates, Registry};
use synapse_core::journal::Journal;
use synapse_core::limits::{Denied, Uploads};
use synapse_core::state::Totals;
use synapse_protocol::identity::now;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};

use clusters::{Clusters, Slot};
use database::{Database, Directory, EVERY};
use engine::{Engine, State};
use metrics::Metrics;
use part::Part;
use ready::Readiness;
use translation::Translations;

pub use database::Storage;
pub use mail::{Mail, Smtp};
pub use synapse_core::limits::{Limits, MIB};

/// What every part of the state uses, once for the process.
struct Common {
    limits: Limits,
    uploads: Uploads,
    downloads: Uploads,
    rates: Rates,
    nonces: Nonces,
    accounts: Accounts,
    totals: Arc<Totals>,
    newcomers: Newcomers,
    mail: Option<Mail>,
    translations: Translations,
    hosts: Vec<String>,
    metrics: Arc<Metrics>,
    metrics_token: Option<String>,
}

/// The clusters that this process answers for, or one part of them.
struct Shared {
    common: Arc<Common>,
    registry: Registry,
    journal: Journal,
    clusters: Clusters,
    /// The part of the clusters, or nothing for all of them.
    part: Option<Part>,
    /// What the servers know of each other, or nothing for a server that runs alone.
    directory: Option<Arc<Directory>>,
    readiness: Readiness,
    /// Becomes true when the server stops, so that what waits for an event ends.
    stopping: watch::Sender<bool>,
}

type App = Arc<Shared>;

/// Waits until the server stops.
async fn told(mut stopping: watch::Receiver<bool>) {
    if stopping.wait_for(|stopping| *stopping).await.is_err() {
        std::future::pending().await
    }
}

impl Common {
    fn new(options: Options, local_key: Option<String>) -> Arc<Self> {
        Arc::new(Self {
            uploads: Uploads::default(),
            downloads: Uploads::default(),
            rates: Rates::new(&options.limits),
            nonces: Nonces::default(),
            accounts: Accounts::new(local_key),
            totals: Arc::default(),
            newcomers: Newcomers::default(),
            mail: options.mail,
            translations: Translations::default(),
            hosts: options.hosts.iter().map(|host| host.to_ascii_lowercase()).collect(),
            limits: options.limits,
            metrics: Arc::default(),
            metrics_token: options.metrics_token,
        })
    }

    /// Forgets what is too old to matter.
    fn tidy(&self) {
        self.rates.forget_full();
        self.accounts.forget_old();
        self.nonces.forget_expired(now());
    }
}

impl Deref for Shared {
    type Target = Common;

    fn deref(&self) -> &Common {
        &self.common
    }
}

impl Shared {
    fn holds(&self, cluster: &str) -> bool {
        self.part.is_none_or(|part| Part::of(cluster) == Some(part))
    }

    /// Whether a node should repeat what this server could not save, because another one may have the part by now.
    fn may_repeat(&self, status: StatusCode) -> bool {
        self.part.is_some() && status == StatusCode::INTERNAL_SERVER_ERROR
    }

    /// Whether another cluster has this email in a part that this one does not see.
    async fn elsewhere(&self, cluster: &str, email: &str) -> Result<bool, Denied> {
        match &self.directory {
            Some(directory) => Ok(directory.email(email).await?.is_some_and(|owner| owner != cluster)),
            None => Ok(false),
        }
    }

    /// The place of a cluster. Lock one at a time.
    fn cluster(&self, id: &str) -> Arc<Slot> {
        self.clusters.slot(id)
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
    /// Where the other servers of the same PostgreSQL state reach this one, such as `http://10.0.0.2:7878`. Without it the server
    /// runs alone.
    pub peer_address: Option<String>,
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
pub async fn serve_until(listener: TcpListener, mut options: Options, stop: oneshot::Receiver<()>) -> std::io::Result<()> {
    match options.peer_address.take() {
        Some(address) => peers::serve(listener, options, &address, stop).await,
        None => serve_alone(listener, options, stop).await,
    }
}

fn local_key(listener: &TcpListener, options: &Options) -> std::io::Result<Option<String>> {
    let port = listener.local_addr()?.port();

    Ok(options.local_keys.as_ref().and_then(|folder| write_local_key(&local_key_file(folder, port))))
}

async fn serve_alone(listener: TcpListener, mut options: Options, stop: oneshot::Receiver<()>) -> std::io::Result<()> {
    let database = Database::open(&options.storage, options.database_ca.as_deref()).await?;
    let (storage, nodes, cluster) = (take(&mut options.storage), options.registry.take(), options.cluster.take());
    let local_key = local_key(&listener, &options)?;
    let common = Common::new(options, local_key);

    let state = match database {
        Some(database) => {
            let state = State::load(&common, database, EVERY).await?;

            if let Storage::Sqlite(_) = &storage {
                state.registry.import(nodes)?;
            }

            state
        }
        None => State::in_memory(&common, nodes)?,
    };

    if let Some(cluster) = &cluster {
        state.registry.keep(cluster).await?;
    }

    match &storage {
        Storage::Memory => tracing::info!("state is kept in memory"),
        Storage::Sqlite(path) => tracing::info!("state is kept in {}", path.display()),
        Storage::Postgres(_) => tracing::info!("state is kept in PostgreSQL"),
    }

    let mut engine = Engine::start(common, state, None);
    let app = engine.app.clone();
    let stopping = app.stopping.clone();

    let stopped = async {
        if stop.await.is_ok() {
            stopping.send_replace(true);
        }

        std::future::pending::<Infallible>().await
    };

    let ending = app.stopping.subscribe();
    let router = routes::router(app.clone());

    tokio::select! {
        () = connections::serve(listener, router, app.limits.connections, ending) => {
            let _ = app.journal.saved().await;

            Ok(())
        }
        ended = engine.ended() => ended,
        never = stopped => match never {},
    }
}
