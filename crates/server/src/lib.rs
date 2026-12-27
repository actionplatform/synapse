mod account;
mod address;
mod applications;
mod auth;
mod controller;
mod database;
mod digest;
mod excerpt;
mod files;
mod grpc;
mod history;
mod installs;
mod jobs;
mod journal;
mod leases;
mod limits;
mod live;
mod logs;
mod mail;
mod nodes;
mod nonces;
mod placement;
mod rate;
mod routes;
mod store;
mod tasks;
mod translation;
mod usage;
mod worker;
mod workflow;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::http::StatusCode;
use synapse_protocol::identity::now;
use synapse_protocol::NODE_REPLACED;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use account::Accounts;
use auth::Registry;
use database::Database;
use journal::Journal;
use limits::{Denied, Uploads};
use nonces::Nonces;
use rate::Rates;
use store::Store;
use translation::Translations;

pub use database::Storage;
pub use limits::{Limits, MIB};
pub use mail::{Mail, Smtp};

const MAX_NAME: usize = 255;

const NO_AGENT: Denied = (StatusCode::NOT_FOUND, "no such agent");
const REPLACED: Denied = (StatusCode::CONFLICT, NODE_REPLACED);
const NO_TASK: Denied = (StatusCode::NOT_FOUND, "no such task");
const NOT_LEASED: Denied = (StatusCode::CONFLICT, "the task is not leased to this agent");
const NOT_YOURS: Denied = (StatusCode::FORBIDDEN, "this agent id belongs to another node");

struct Shared {
    limits: Limits,
    registry: Registry,
    journal: Journal,
    uploads: Uploads,
    rates: Rates,
    nonces: Nonces,
    accounts: Accounts,
    translations: Translations,
    hosts: Vec<String>,
    store: Mutex<Store>,
}

type App = Arc<Shared>;

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Default)]
pub struct Options {
    /// The file of node keys when the state is in memory. A new SQLite file starts with its keys.
    pub registry: Option<PathBuf>,
    pub storage: Storage,
    /// The id of a cluster that existed before the owners, accepted even when the state does not know it.
    pub cluster: Option<String>,
    /// The names agents reach the server by. Empty to trust the name in each request.
    pub hosts: Vec<String>,
    pub limits: Limits,
    /// How the owners receive the link that sets a new password.
    pub mail: Option<Mail>,
    /// The folder for the key that lets `synapse reset-password` run on this machine.
    pub local_keys: Option<PathBuf>,
}

/// The file with the key of the server on this port.
pub fn local_key_file(folder: &std::path::Path, port: u16) -> PathBuf {
    folder.join(format!("server-{port}.key"))
}

pub async fn serve(bind: &str, options: Options) -> std::io::Result<()> {
    let listener = TcpListener::bind(bind).await?;
    println!("synapse server listening on {}", listener.local_addr()?);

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

/// Serves until `stop` receives a message, then waits for the last changes to be saved.
pub async fn serve_until(listener: TcpListener, options: Options, stop: oneshot::Receiver<()>) -> std::io::Result<()> {
    let database = Database::open(&options.storage).await?;

    let (journal, registry, store, writer) = match database {
        Some(mut database) => {
            let (journal, inbox) = Journal::open();
            let registry = Registry::durable(journal.clone());
            let mut store = Store::new(options.limits.clone(), journal.clone());

            database.load(&registry, &mut store).await?;

            if let Storage::Sqlite(_) = &options.storage {
                registry.import(options.registry)?;
            }

            (journal, registry, store, Some(tokio::spawn(database.write_all(inbox))))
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
        Storage::Memory => println!("state is kept in memory"),
        Storage::Sqlite(path) => println!("state is kept in {}", path.display()),
        Storage::Postgres(_) => println!("state is kept in PostgreSQL"),
    }

    let port = listener.local_addr()?.port();
    let local_key = options.local_keys.and_then(|folder| account::write_local_key(&local_key_file(&folder, port)));

    let shared: App = Arc::new(Shared {
        registry,
        journal: journal.clone(),
        uploads: Uploads::default(),
        rates: Rates::new(&options.limits),
        nonces: Nonces::default(),
        accounts: Accounts::new(options.mail, local_key),
        translations: Translations::default(),
        hosts: options.hosts.iter().map(|host| host.to_ascii_lowercase()).collect(),
        store: Mutex::new(store),
        limits: options.limits,
    });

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
            cleaned.lock().reap();
            cleaned.rates.forget_full();
            cleaned.accounts.forget_old();
            cleaned.nonces.forget_expired(now());
        }
    });

    let app = routes::router(shared);

    let ended = tokio::select! {
        served = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()) => served,
        written = writing => written,
        reaped = &mut reaper => reaped.map_err(std::io::Error::other),
        Ok(()) = stop => {
            let _ = journal.saved().await;

            Ok(())
        }
    };

    reaper.abort();

    ended
}
