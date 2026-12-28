use std::convert::Infallible;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use synapse_core::accounts::Registry;
use synapse_core::journal::{repairing, Inbox, Journal, Lost};
use synapse_core::state::Store;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

use crate::clusters::Clusters;
use crate::connections::LAST_ANSWERS;
use crate::database::{Database, Directory};
use crate::part::Part;
use crate::ready::Readiness;
use crate::{App, Common, Shared};

/// What a server holds in memory, and where its changes go.
pub struct State {
    pub registry: Registry,
    journal: Journal,
    store: Store,
    writing: Option<(Database, Inbox)>,
}

impl State {
    /// Reads the clusters whose id is like `clusters`, a pattern of SQL.
    pub async fn load(common: &Common, mut database: Database, clusters: &str) -> io::Result<Self> {
        let (journal, inbox) = Journal::open();
        let registry = Registry::counting(journal.clone(), common.newcomers.clone());
        let mut store = Store::counting(common.limits.clone(), journal.clone(), common.totals.clone());

        database.load(clusters, &registry, &mut store).await?;

        Ok(Self {
            registry,
            journal,
            store,
            writing: Some((database, inbox)),
        })
    }

    pub fn in_memory(common: &Common, nodes: Option<PathBuf>) -> io::Result<Self> {
        let journal = Journal::default();

        Ok(Self {
            registry: Registry::load(nodes)?,
            store: Store::counting(common.limits.clone(), journal.clone(), common.totals.clone()),
            journal,
            writing: None,
        })
    }
}

/// A state with the work that keeps it going.
pub struct Engine {
    pub app: App,
    writer: Option<JoinHandle<io::Result<()>>>,
    reaper: JoinHandle<()>,
    repairs: JoinHandle<()>,
}

impl Engine {
    /// `place` names the part of the state, for a server that shares it.
    pub fn start(common: Arc<Common>, state: State, place: Option<(Part, Arc<Directory>)>) -> Self {
        let (lost, refused) = mpsc::unbounded_channel();
        let metrics = common.metrics.clone();
        let (part, directory) = place.unzip();

        let writer = state.writing.map(|(database, inbox)| tokio::spawn(database.write_all(inbox, lost, metrics.clone())));

        let app = Arc::new(Shared {
            registry: state.registry,
            journal: state.journal,
            clusters: Clusters::new(state.store, metrics),
            part,
            directory,
            readiness: Readiness::default(),
            stopping: watch::Sender::default(),
            common,
        });

        Self {
            writer,
            reaper: tokio::spawn(reap(app.clone())),
            repairs: tokio::spawn(repair(app.clone(), refused)),
            app,
        }
    }

    /// Waits until the state cannot be kept any more.
    pub async fn ended(&mut self) -> io::Result<()> {
        let writing = async {
            match &mut self.writer {
                Some(writer) => writer.await.unwrap_or_else(|error| Err(io::Error::other(error))),
                None => std::future::pending().await,
            }
        };

        tokio::select! {
            written = writing => written,
            reaped = &mut self.reaper => reaped.map_err(io::Error::other),
        }
    }

    /// Lets the open requests end, saves the last changes and leaves the database. `open` closes with the last request.
    pub async fn close(mut self, mut open: mpsc::Receiver<Infallible>) {
        self.app.stopping.send_replace(true);

        let _ = timeout(LAST_ANSWERS, open.recv()).await;

        self.reaper.abort();

        let _ = self.app.journal.saved().await;

        if let Some(writer) = self.writer.take() {
            writer.abort();

            let _ = writer.await;
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.app.stopping.send_replace(true);
        self.reaper.abort();
        self.repairs.abort();

        if let Some(writer) = &self.writer {
            writer.abort();
        }
    }
}

async fn reap(app: App) {
    loop {
        sleep(Duration::from_secs(1)).await;

        let started = Instant::now();

        for (id, slot) in app.clusters.all() {
            let empty = {
                let mut store = slot.lock();

                store.reap_cluster(&id);
                store.is_empty()
            };

            drop(slot);

            if empty {
                app.clusters.forget(&id);
            }

            tokio::task::yield_now().await;
        }

        app.metrics.reap.time(started.elapsed());

        if app.part.is_none() {
            app.tidy();
        }
    }
}

async fn repair(app: App, mut refused: mpsc::UnboundedReceiver<Lost>) {
    while let Some(item) = refused.recv().await {
        repairing(|| app.cluster(&item.0).lock().save_again(&item));
    }
}
