mod account;
mod address;
mod applications;
mod auth;
mod compression;
mod database;
mod digest;
mod files;
mod grpc;
mod installs;
mod jobs;
mod leases;
mod logs;
mod mail;
mod nodes;
mod routes;
mod tasks;
mod translation;
mod worker;
mod workflows;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::serve::{ListenerExt, TapIo};
use synapse_core::accounts::{write_local_key, Accounts, Nonces, Rates, Registry};
use synapse_core::journal::Journal;
use synapse_core::limits::Uploads;
use synapse_core::state::Store;
use synapse_protocol::identity::now;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use database::Database;
use translation::Translations;

pub use database::Storage;
pub use mail::{Mail, Smtp};
pub use synapse_core::limits::{Limits, MIB};

struct Shared {
    limits: Limits,
    registry: Registry,
    journal: Journal,
    uploads: Uploads,
    rates: Rates,
    nonces: Nonces,
    accounts: Accounts,
    mail: Option<Mail>,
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

/// Sends small answers at once, without waiting for the client to acknowledge the earlier ones.
fn without_delay(listener: TcpListener) -> TapIo<TcpListener, fn(&mut TcpStream)> {
    listener.tap_io(|stream| {
        if let Err(error) = stream.set_nodelay(true) {
            eprintln!("could not set TCP_NODELAY: {error}");
        }
    })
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
    let local_key = options.local_keys.and_then(|folder| write_local_key(&local_key_file(&folder, port)));

    let shared: App = Arc::new(Shared {
        registry,
        journal: journal.clone(),
        uploads: Uploads::default(),
        rates: Rates::new(&options.limits),
        nonces: Nonces::default(),
        accounts: Accounts::new(local_key),
        mail: options.mail,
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

            let clusters = cleaned.lock().cluster_ids();

            for cluster in clusters {
                cleaned.lock().reap_cluster(&cluster);
                tokio::task::yield_now().await;
            }

            cleaned.rates.forget_full();
            cleaned.accounts.forget_old();
            cleaned.nonces.forget_expired(now());
        }
    });

    let app = routes::router(shared);

    let ended = tokio::select! {
        served = axum::serve(without_delay(listener), app.into_make_service_with_connect_info::<SocketAddr>()) => served,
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

#[cfg(test)]
mod tests {
    use axum::serve::Listener;

    use super::*;

    #[tokio::test]
    async fn accepted_connections_have_no_delay() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut listener = without_delay(listener);

        let (client, (accepted, _)) = tokio::join!(TcpStream::connect(address), listener.accept());

        assert!(client.is_ok());
        assert!(accepted.nodelay().unwrap());
    }
}
