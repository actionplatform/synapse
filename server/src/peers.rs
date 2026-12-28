mod hops;
mod proof;
mod share;

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::io;
use std::mem::take;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures_util::future::join_all;
use serde::Deserialize;
use synapse_core::accounts::{digest, Rates};
use synapse_core::limits::Denied;
use synapse_link::SERVICE_PATH;
use synapse_protocol::cluster;
use synapse_protocol::identity::KEY_HEADER;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{sleep, timeout, Instant};
use tower_service::Service;

use crate::auth::{self, MOVED};
use crate::connections::{self, Answer};
use crate::database::{Database, Directory, View};
use crate::engine::{self, Engine};
use crate::part::Part;
use crate::ready::Verdict;
use crate::{account, address, grpc, local_key, metrics, ready, routes, told, App, Common, Options, Storage};
use hops::{Failure, Hops};
use proof::{Hop, Proofs};
use share::{Free, Share};

/// How often a server looks at the others.
const TICK: Duration = Duration::from_secs(1);
const LOOK: Duration = Duration::from_secs(5);
/// What a server saw counts for this long.
const FRESH: Duration = Duration::from_secs(10);
/// A server that cannot look at the others for this long ends, as one that runs alone does without its database.
const BLIND: Duration = Duration::from_secs(60);
/// How long the parts stay where they are after a server failed to take one.
const REST: Duration = Duration::from_secs(60);
const HEARTBEAT: Duration = Duration::from_secs(5);
const HEARTBEAT_ANSWER: Duration = Duration::from_secs(4);
/// As long as the writer waits for a database that is gone.
const SILENT: Duration = Duration::from_secs(60);
/// How long a request waits for a part that moves.
const MOVING: Duration = Duration::from_secs(15);
const PAUSE: Duration = Duration::from_millis(100);
const MOST_HOPS: u32 = 3;

/// A part that this server has.
#[derive(Clone)]
struct Place {
    app: App,
    router: Router,
    /// Closes when the last request ended.
    open: mpsc::Sender<Infallible>,
}

/// What answers for a request.
enum Owner {
    Here(Place),
    There(String),
}

/// A server that shares the state with others.
struct Peers {
    common: Arc<Common>,
    directory: Arc<Directory>,
    /// Another one each time that the server starts.
    id: String,
    address: String,
    url: String,
    authority: Option<PathBuf>,
    proofs: Proofs,
    hops: Hops,
    /// Counts the requests of who is not a node where they arrive, before anything is looked up for them.
    arrivals: Rates,
    view: RwLock<(Instant, View)>,
    places: RwLock<BTreeMap<Part, Place>>,
    stopping: watch::Sender<bool>,
}

type Fleet = Arc<Peers>;

/// The part of a request body that tells whose it is.
#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    email: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    token: String,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

/// The host and the port of `http://host:port`.
fn authority(address: &str) -> io::Result<String> {
    let uri: Uri = address.parse().map_err(|_| invalid("the peer address is not a valid address"))?;

    match (uri.scheme_str(), uri.authority(), uri.path()) {
        (Some("http"), Some(authority), "/") if authority.port().is_some() && !authority.as_str().contains('@') => {
            Ok(authority.to_string())
        }
        _ => Err(invalid("the peer address must be like http://10.0.0.2:7878")),
    }
}

/// Serves the parts of the state that this server takes, and passes on the requests for the others.
pub async fn serve(listener: TcpListener, mut options: Options, address: &str, stop: oneshot::Receiver<()>) -> io::Result<()> {
    let address = authority(address)?;

    let Storage::Postgres(url) = take(&mut options.storage) else {
        return Err(invalid("only a state in PostgreSQL can have several servers"));
    };

    if options.cluster.is_some() {
        return Err(invalid("a cluster without an owner needs a server that runs alone"));
    }

    let authority = options.database_ca.take();
    let directory = Arc::new(Directory::open(&url, authority.as_deref()).await?);
    let proofs = Proofs::new(directory.secret().await?);
    let local_key = local_key(&listener, &options)?;

    let fleet = Arc::new(Peers {
        arrivals: Rates::new(&options.limits),
        common: Common::new(options, local_key),
        directory,
        id: cluster::random(),
        address,
        url,
        authority,
        proofs,
        hops: Hops::default(),
        view: RwLock::new((Instant::now(), View::default())),
        places: RwLock::default(),
        stopping: watch::Sender::default(),
    });

    tracing::info!("state is kept in PostgreSQL and shared with other servers, which reach this one at {}", fleet.address);

    let stopping = fleet.stopping.clone();

    let stopped = async {
        if stop.await.is_ok() {
            stopping.send_replace(true);
        }

        std::future::pending::<Infallible>().await
    };

    let serving = connections::serve(listener, router(&fleet), fleet.common.limits.connections, fleet.stopping.subscribe());
    let keeping = fleet.keep();

    let served = async {
        tokio::pin!(serving, keeping);

        tokio::select! {
            () = &mut serving => keeping.await,
            kept = &mut keeping => {
                if kept.is_ok() {
                    serving.await;
                }

                kept
            }
        }
    };

    tokio::select! {
        served = served => served,
        never = stopped => match never {},
    }
}

fn router(fleet: &Fleet) -> Router {
    routes::pages()
        .route("/ready", get(read_ready))
        .route("/metrics", get(read_metrics))
        .layer(routes::compressed())
        .fallback(answer)
        .with_state(fleet.clone())
}

async fn read_ready(State(fleet): State<Fleet>) -> (StatusCode, Json<serde_json::Value>) {
    let verdict = fleet.verdict().await;
    let stopping = *fleet.stopping.borrow();

    ready::answer(stopping, verdict)
}

async fn read_metrics(State(fleet): State<Fleet>, headers: HeaderMap) -> Response {
    let apps: Vec<App> = fleet.here().into_iter().map(|place| place.app).collect();

    metrics::answer(&fleet.common, &apps, Some(apps.len()), &headers).await
}

async fn answer(State(fleet): State<Fleet>, request: Request) -> Response {
    fleet.answer(request).await.unwrap_or_else(IntoResponse::into_response)
}

/// Returns when the database stopped answering to a part.
async fn silence(app: &App) {
    let mut heard = Instant::now();

    while heard.elapsed() < SILENT {
        sleep(HEARTBEAT).await;

        if app.journal.answers(HEARTBEAT_ANSWER).await {
            heard = Instant::now();
        }
    }
}

impl Place {
    async fn answer(mut self, request: Request) -> Response {
        let answer = match self.router.call(request).await {
            Ok(answer) => answer,
            Err(never) => match never {},
        };

        answer.map(|body| {
            Body::new(Answer {
                body,
                _kept: self.open,
            })
        })
    }
}

impl Peers {
    fn here(&self) -> Vec<Place> {
        self.places.read().unwrap_or_else(PoisonError::into_inner).values().cloned().collect()
    }

    fn remove(&self, part: Part) {
        self.places.write().unwrap_or_else(PoisonError::into_inner).remove(&part);
    }

    /// Whether the server knows the others and all its parts can work. It may have none yet.
    async fn verdict(&self) -> Verdict {
        let seen = self.view.read().unwrap_or_else(PoisonError::into_inner).0;

        if seen.elapsed() >= FRESH {
            return Err("the database does not answer");
        }

        let checks = self.here().into_iter().map(|place| async move { ready::check(&place.app).await });

        join_all(checks).await.into_iter().collect()
    }

    /// The server that answers for a part now, or for any part.
    fn owner(&self, part: Option<Part>) -> Option<Owner> {
        let here = {
            let places = self.places.read().unwrap_or_else(PoisonError::into_inner);

            match part {
                Some(part) => places.get(&part).cloned(),
                None => places.values().next().cloned(),
            }
        };

        if let Some(place) = here {
            return Some(Owner::Here(place));
        }

        let view = self.view.read().unwrap_or_else(PoisonError::into_inner);
        let (_, view) = &*view;

        let mut owners = match part {
            Some(part) => view.owners.get(&part).into_iter().collect::<Vec<_>>(),
            None => view.owners.values().collect(),
        };

        owners.retain(|owner| **owner != self.id);

        let address = owners.into_iter().find_map(|owner| view.servers.get(owner)).cloned();

        address.map(Owner::There)
    }

    /// The part of a cluster that a body names.
    async fn part_of_body(&self, path: &str, body: &[u8]) -> Result<Option<Part>, Denied> {
        let Ok(named) = serde_json::from_slice::<Named>(body) else {
            return Ok(None);
        };

        match path {
            "/v1/sessions/claim" => Ok(Part::of(&named.code)),
            "/v1/password/reset" => Ok(Part::of(&named.token)),
            _ => {
                let Some(email) = cluster::email(&named.email) else {
                    return Ok(None);
                };

                let found = self.directory.email(&email).await?;

                Ok(Part::of(&found.unwrap_or_else(|| self.proofs.scatter(&email))))
            }
        }
    }

    /// The part that a request asks for, or nothing when any server can answer. It reads the body only when it is small.
    async fn part_of(&self, parts: &Parts, body: &mut Body) -> Result<Option<Part>, Denied> {
        if parts.headers.contains_key(KEY_HEADER) {
            return Ok(Part::of(&auth::named_cluster(parts)));
        }

        let path = parts.uri.path();

        if parts.method == Method::POST && routes::OPEN.contains(&path) {
            let bytes = auth::receive_small(take(body)).await?;

            *body = Body::from(bytes.clone());

            return self.part_of_body(path, &bytes).await;
        }

        let Some(token) = auth::bearer(&parts.headers) else {
            return Ok(None);
        };

        let cluster = if cluster::valid_key(token) {
            self.directory.application(&digest(token)).await?
        } else if cluster::valid_session(token) {
            self.directory.session(&digest(token)).await?
        } else if cluster::valid_admin(token) {
            Some(cluster::id(&cluster::join_token(token)))
        } else {
            None
        };

        Ok(cluster.as_deref().and_then(Part::of))
    }

    async fn answer(&self, request: Request) -> Result<Response, Denied> {
        let (mut parts, mut body) = request.into_parts();

        let mut hop = self.proofs.take(&mut parts)?.unwrap_or_else(|| Hop {
            peer: proof::peer(&parts),
            count: 0,
            local: false,
        });

        if parts.uri.path().starts_with(SERVICE_PATH) {
            grpc::check_version(parts.version)?;
        }

        if hop.count == 0 && !parts.headers.contains_key(KEY_HEADER) {
            let address = address::of(&parts, &self.common.limits.dashboards);

            if let Err(denied) = self.arrivals.address(address, address::peer(&parts), false) {
                auth::discard_brief(body).await;

                return Err(denied);
            }
        }

        if !hop.local && parts.uri.path() == routes::RESET_HERE {
            if let Ok(local) = account::check_local(&self.common, &parts.headers) {
                parts.extensions.insert(local);
                hop.local = true;
            }
        }

        hop.count += 1;

        let part = self.part_of(&parts, &mut body).await?;
        let deadline = Instant::now() + MOVING;

        loop {
            match self.owner(part) {
                Some(Owner::Here(place)) => return Ok(place.answer(Request::from_parts(parts, body)).await),
                Some(Owner::There(address)) if hop.count <= MOST_HOPS => match self.hops.reach(&address, &parts).await {
                    Ok(road) => {
                        self.proofs.sign(&hop, &mut parts);

                        match road.send(&address, parts, body).await {
                            Ok(answer) => return Ok(answer),
                            Err(Failure::Broken(denied)) => return Err(denied),
                            Err(Failure::Unsent(request)) => (parts, body) = request.into_parts(),
                        }
                    }
                    Err(error) => tracing::warn!("the server at {address} cannot be reached: {error}"),
                },
                _ => {}
            }

            if Instant::now() >= deadline || *self.stopping.borrow() {
                return Err(MOVED);
            }

            sleep(PAUSE).await;
        }
    }

    async fn load(&self, part: Part) -> io::Result<Option<Engine>> {
        let Some(database) = Database::open_part(&self.url, self.authority.as_deref(), part).await? else {
            return Ok(None);
        };

        self.directory.take(part, &self.id).await;

        let state = engine::State::load(&self.common, database, &part.pattern()).await?;

        Ok(Some(Engine::start(self.common.clone(), state, Some((part, self.directory.clone())))))
    }

    /// Takes a part and answers for it until it is told to give it up, or loses it.
    async fn hold(self: Arc<Self>, part: Part, leave: watch::Receiver<bool>) {
        let mut engine = match self.load(part).await {
            Ok(Some(engine)) => engine,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!("part {part} was not taken: {error}");
                self.directory.give_up(part, &self.id).await;

                return;
            }
        };

        let (open, closed) = mpsc::channel(1);

        let place = Place {
            app: engine.app.clone(),
            router: routes::router(engine.app.clone()),
            open,
        };

        let app = engine.app.clone();

        self.places.write().unwrap_or_else(PoisonError::into_inner).insert(part, place);
        tracing::info!("this server answers for part {part}");

        let lost = tokio::select! {
            ended = engine.ended() => Some(ended.err().map_or_else(|| "its work ended".to_string(), |error| error.to_string())),
            () = silence(&app) => Some("the database does not answer".to_string()),
            () = told(leave) => None,
        };

        self.remove(part);

        match lost {
            Some(reason) => {
                tracing::warn!("part {part} was lost: {reason}");
                drop(engine);
            }
            None => {
                engine.close(closed).await;
                tracing::info!("part {part} was given up");
            }
        }

        self.directory.give_up(part, &self.id).await;
    }

    async fn look(&self) -> Option<View> {
        let seen = match timeout(LOOK, self.directory.look(&self.id, &self.address)).await {
            Ok(Ok(view)) => Ok(view),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err("no answer".to_string()),
        };

        match seen {
            Ok(view) => {
                *self.view.write().unwrap_or_else(PoisonError::into_inner) = (Instant::now(), view.clone());

                Some(view)
            }
            Err(error) => {
                tracing::warn!("the other servers cannot be seen: {error}");

                if let Ok(Err(error)) = timeout(LOOK, self.directory.connect_again()).await {
                    tracing::warn!("{error}");
                }

                None
            }
        }
    }

    /// Tells the others again about the parts that they do not find here.
    async fn remind(&self, view: &View) {
        let parts: Vec<Part> = self.places.read().unwrap_or_else(PoisonError::into_inner).keys().copied().collect();

        for part in parts.into_iter().filter(|part| view.owners.get(part) != Some(&self.id)) {
            self.directory.take(part, &self.id).await;
        }
    }

    fn share(&self, view: &View, mine: usize) -> Share {
        let others = view.servers.keys().filter(|server| **server != self.id);
        let count =
            |server: &String| view.owners.iter().filter(|(part, owner)| *owner == server && view.held.contains(part)).count();

        Share {
            mine,
            others: others.map(count).collect(),
        }
    }

    /// Takes the parts that this server should have, and gives them up when it stops.
    async fn keep(self: &Arc<Self>) -> io::Result<()> {
        let mut holds: HashMap<Part, (watch::Sender<bool>, AbortHandle)> = HashMap::new();
        let mut tasks = JoinSet::new();
        let mut free = Free::default();
        let mut rested = Instant::now();
        let mut seen = Instant::now();
        let start = usize::from_str_radix(&self.id[..4], 16).unwrap_or_default();

        while !*self.stopping.borrow() {
            while tasks.try_join_next().is_some() {}

            for (part, _) in holds.extract_if(|_, (_, task)| task.is_finished()) {
                self.remove(part);
            }

            self.common.tidy();
            self.arrivals.forget_full();

            if let Some(view) = self.look().await {
                seen = Instant::now();
                free.look(&view.held);
                self.remind(&view).await;

                let share = self.share(&view, holds.len());

                if free.has_overdue() {
                    rested = Instant::now() + REST;
                }

                for part in free.choose(share.missing(), start) {
                    if holds.contains_key(&part) {
                        continue;
                    }

                    let (leave, left) = watch::channel(false);
                    let task = tasks.spawn(self.clone().hold(part, left));

                    holds.insert(part, (leave, task));
                }

                let leaving = holds.values().any(|(leave, _)| *leave.borrow());

                if share.too_many() && free.is_empty() && !leaving && Instant::now() >= rested {
                    if let Some((leave, _)) = holds.values().next() {
                        leave.send_replace(true);
                    }
                }
            } else if seen.elapsed() >= BLIND {
                return Err(io::Error::other("database: it does not answer"));
            }

            tokio::select! {
                () = sleep(TICK) => {}
                () = told(self.stopping.subscribe()) => {}
            }
        }

        self.directory.leave(&self.id).await;

        for (leave, _) in holds.values() {
            leave.send_replace(true);
        }

        while tasks.join_next().await.is_some() {}

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peer_address_has_a_host_and_a_port() {
        assert_eq!(authority("http://10.0.0.2:7878").unwrap(), "10.0.0.2:7878");
        assert_eq!(authority("http://server-1.internal:80/").unwrap(), "server-1.internal:80");

        for address in ["", "10.0.0.2:7878", "https://10.0.0.2:7878", "http://10.0.0.2", "http://a@b:1", "http://10.0.0.2:1/x"] {
            assert!(authority(address).is_err(), "{address}");
        }
    }
}
