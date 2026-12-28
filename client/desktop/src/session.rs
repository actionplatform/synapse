use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use reqwest::Url;
use serde::Serialize;
use synapse_agent::{Config, Control};
use synapse_core::accounts::new_owner;
use synapse_protocol::cluster;
use synapse_protocol::identity::create_nonce;
use synapse_protocol::{Client, Credentials, Rejected};
use tokio::sync::oneshot;

use crate::network;
use crate::settings::{Agent, Mode, Server, Settings};

const STOP_LIMIT: Duration = Duration::from_secs(10);
const OLD_WORK: &str = "work.old-";
const REVOKED: &str = "This machine was revoked. Leave the cluster and join again to add it as a new node.";

type Failure = Arc<Mutex<String>>;

struct RunningServer {
    port: u16,
    shared: bool,
    stop: oneshot::Sender<()>,
    thread: JoinHandle<()>,
}

enum Active {
    Nothing,
    Server(RunningServer),
    Agent(Arc<Control>),
}

/// Where the window finds the cluster, readable while a slow change holds the session.
#[derive(Clone, Default)]
pub struct Reach(Arc<Mutex<Route>>);

#[derive(Clone, Default)]
struct Route {
    upstream: Option<String>,
    offered: Offered,
}

/// What other machines can join.
#[derive(Clone, Default)]
enum Offered {
    #[default]
    Nothing,
    Lan(u16),
    Upstream,
}

impl Reach {
    fn read(&self) -> Route {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    fn publish(&self, upstream: Option<String>, offered: Offered) {
        *self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Route { upstream, offered };
    }

    /// The address the dashboard reads from.
    pub fn upstream(&self) -> Option<String> {
        self.read().upstream
    }

    /// The addresses other machines use to join.
    pub fn addresses(&self) -> Vec<String> {
        let route = self.read();

        match route.offered {
            Offered::Nothing => Vec::new(),
            Offered::Lan(port) => network::lan_addresses(&network::interfaces())
                .into_iter()
                .map(|address| format!("http://{address}:{port}"))
                .collect(),
            Offered::Upstream => route.upstream.into_iter().collect(),
        }
    }
}

/// Deletes the work of earlier runs without making the window wait for it.
fn discard_work(dir: &Path) {
    let work = dir.join("work");

    if fs::rename(&work, dir.join(format!("{OLD_WORK}{}", create_nonce()))).is_err() {
        let _ = fs::remove_dir_all(work);
    }

    let dir = dir.to_path_buf();

    thread::spawn(move || {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };

        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(OLD_WORK) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    });
}

/// What this machine does now, and the settings that bring it back after a restart.
pub struct Session {
    dir: PathBuf,
    port: u16,
    settings: Settings,
    active: Active,
    failure: Failure,
    reach: Reach,
}

#[derive(Serialize)]
pub struct AgentState {
    joined: bool,
    revoked: bool,
    running: usize,
    completed: u64,
    failed: u64,
    message: String,
}

#[derive(Serialize)]
pub struct ClusterState {
    email: Option<String>,
}

#[derive(Serialize)]
pub struct State {
    mode: Option<Mode>,
    /// The cluster this machine already created, if any.
    cluster: Option<ClusterState>,
    signed_in: bool,
    addresses: Vec<String>,
    shared: bool,
    remote_install: bool,
    token: Option<String>,
    error: String,
    agent: Option<AgentState>,
}

fn set(failure: &Failure, message: String) {
    *failure.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = message;
}

fn server_address(text: &str) -> Result<String> {
    let text = text.trim().trim_end_matches('/');
    let url = Url::parse(text).map_err(|_| anyhow!("write the address as http://HOST:7878 or https://HOST"))?;

    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        bail!("write the address as http://HOST:7878 or https://HOST");
    }

    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        bail!("the address takes no user, password or query");
    }

    Ok(text.to_string())
}

fn checked(owner: Credentials) -> Result<Credentials> {
    new_owner(owner).map_err(|(_, reason)| anyhow!(reason))
}

impl Session {
    pub fn open(dir: PathBuf, port: u16) -> Self {
        discard_work(&dir);

        let (settings, problem) = match Settings::load(&dir) {
            Ok(settings) => (settings, String::new()),
            Err(error) => (Settings::default(), format!("could not read the settings: {error:#}")),
        };

        let mut session = Self {
            dir,
            port,
            settings,
            active: Active::Nothing,
            failure: Arc::new(Mutex::new(problem)),
            reach: Reach::default(),
        };

        if let Err(error) = session.resume() {
            set(&session.failure, format!("{error:#}"));
        }

        session
    }

    fn resume(&mut self) -> Result<()> {
        match (self.settings.mode, &self.settings.server, &self.settings.agent) {
            (Some(Mode::Server), Some(server), _) => {
                let active = self.launch_server(server.shared, Some(&server.token))?;

                self.activate(active);
            }
            (Some(Mode::Agent), _, Some(agent)) => {
                let active = self.launch_agent(agent.clone());

                self.activate(active);
            }
            _ => {}
        }

        Ok(())
    }

    /// The first start creates the cluster and needs an owner. Later ones may add an owner that is missing.
    pub fn start_server(&mut self, shared: bool, owner: Option<Credentials>) -> Result<()> {
        let owner = owner.map(checked).transpose()?;
        let previous = self.settings.server.clone();

        if previous.is_none() && owner.is_none() {
            bail!("choose the email and the password of the owner");
        }

        self.close();

        let mut server = Server {
            token: previous.as_ref().map_or_else(cluster::create_token, |server| server.token.clone()),
            shared,
            email: previous.as_ref().and_then(|server| server.email.clone()),
        };

        self.settings.server = Some(server.clone());
        self.settings.save(&self.dir)?;

        let created = self.launch(&server, previous.is_some(), owner.as_ref());

        if let Err(error) = created {
            self.close();
            self.settings.server = previous;
            self.settings.save(&self.dir)?;

            return Err(error);
        }

        server.email = owner.map(|owner| owner.email).or(server.email);

        self.settings.server = Some(server);
        self.settings.mode = Some(Mode::Server);

        self.settings.save(&self.dir)
    }

    fn launch(&mut self, server: &Server, known: bool, owner: Option<&Credentials>) -> Result<()> {
        let active = self.launch_server(server.shared, known.then_some(server.token.as_str()))?;

        self.activate(active);

        let (Some(owner), Some(address)) = (owner, self.upstream()) else {
            return Ok(());
        };

        let created = Client::new(&address, &server.token)?.create_cluster(owner);

        created.map(drop).map_err(|error| {
            let stopped = self.failure();

            match error.downcast::<Rejected>() {
                Ok(rejected) => anyhow!(rejected.reason),
                Err(_) if !stopped.is_empty() => anyhow!(stopped),
                Err(error) => error,
            }
        })
    }

    fn failure(&self) -> String {
        self.failure.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Joins as a machine and opens the screens of the cluster for its owner.
    pub fn sign_in(&mut self, address: &str, owner: &Credentials) -> Result<()> {
        let address = server_address(address)?;

        let signed_in = Client::new(&address, "")?.sign_in(owner).and_then(|session| {
            let cluster = Client::new(&address, &session.token)?.cluster()?;

            Ok((session.token, cluster.join_token))
        });

        let (session, token) = signed_in.map_err(|error| match error.downcast::<Rejected>() {
            Ok(rejected) => anyhow!(rejected.reason),
            Err(error) => error,
        })?;

        self.start_agent(Agent {
            address,
            token,
            session: Some(session),
        })
    }

    /// Closes the screens of the cluster. The machine keeps working for it.
    pub fn sign_out(&mut self) -> Result<()> {
        if let Some(agent) = &mut self.settings.agent {
            agent.session = None;
        }

        self.settings.save(&self.dir)
    }

    pub fn join(&mut self, address: &str, token: &str) -> Result<()> {
        let address = server_address(address)?;
        let token = token.trim().to_string();

        if !cluster::valid_join(&token) && !cluster::valid_admin(&token) {
            bail!("this is not a cluster token");
        }

        self.start_agent(Agent {
            address,
            token,
            session: None,
        })
    }

    fn start_agent(&mut self, agent: Agent) -> Result<()> {
        self.retire()?;

        self.settings.agent = Some(agent.clone());
        self.settings.mode = Some(Mode::Agent);
        self.settings.save(&self.dir)?;

        let active = self.launch_agent(agent);

        self.activate(active);

        Ok(())
    }

    pub fn allow_remote_install(&mut self, allowed: bool) -> Result<()> {
        self.settings.no_remote_install = !allowed;

        if let Active::Agent(control) = &self.active {
            control.set_remote_install(allowed);
        }

        self.settings.save(&self.dir)
    }

    /// Stops the work and asks for a mode again. The cluster of the local server keeps its token.
    pub fn leave(&mut self) -> Result<()> {
        self.retire()?;
        self.settings.mode = None;
        self.settings.agent = None;

        self.settings.save(&self.dir)
    }

    /// Stops the work, and forgets the key of a revoked node so that the next one joins with a new key.
    fn retire(&mut self) -> Result<()> {
        let revoked = matches!(&self.active, Active::Agent(control) if control.status().revoked);

        self.close();

        if revoked && self.key_file().is_file() {
            fs::remove_file(self.key_file()).context("could not delete the key of the revoked node")?;
        }

        Ok(())
    }

    fn key_file(&self) -> PathBuf {
        self.dir.join("node.key")
    }

    pub fn close(&mut self) {
        set(&self.failure, String::new());

        match self.activate(Active::Nothing) {
            Active::Nothing => {}
            Active::Agent(control) => {
                control.stop_commands(STOP_LIMIT);
            }
            Active::Server(server) => {
                let _ = server.stop.send(());
                let _ = server.thread.join();
            }
        }
    }

    fn activate(&mut self, active: Active) -> Active {
        let previous = std::mem::replace(&mut self.active, active);
        let offered = match &self.active {
            Active::Server(server) if server.shared => Offered::Lan(server.port),
            Active::Agent(_) => Offered::Upstream,
            _ => Offered::Nothing,
        };

        self.reach.publish(self.upstream(), offered);

        previous
    }

    pub fn reach(&self) -> Reach {
        self.reach.clone()
    }

    /// `known` is the token of a cluster that already exists, which may have no owner.
    fn launch_server(&self, shared: bool, known: Option<&str>) -> Result<Active> {
        let host = if shared { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        let listener = TcpListener::bind((host, self.port))
            .with_context(|| format!("could not open port {}; another server may be using it", self.port))?;
        let port = listener.local_addr()?.port();

        listener.set_nonblocking(true)?;

        let runtime = tokio::runtime::Runtime::new()?;
        let (stop, stopped) = oneshot::channel();
        let failure = self.failure.clone();
        let options = synapse_server::Options {
            storage: synapse_server::Storage::Sqlite(self.dir.join("synapse.db")),
            registry: Some(self.dir.join("nodes.json")),
            cluster: known.map(|token| cluster::id(&cluster::join_token(token))),
            local_keys: Some(self.dir.clone()),
            ..Default::default()
        };

        let thread = thread::spawn(move || {
            let served = runtime.block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener)?;

                synapse_server::serve_until(listener, options, stopped).await
            });

            if let Err(error) = served {
                synapse_telemetry::failed("server", &error);
                set(&failure, format!("the server stopped: {error}"));
            }
        });

        Ok(Active::Server(RunningServer {
            port,
            shared,
            stop,
            thread,
        }))
    }

    fn launch_agent(&self, agent: Agent) -> Active {
        let control = Arc::new(Control::default());
        let watched = control.clone();

        control.set_remote_install(!self.settings.no_remote_install);

        let config = Config {
            server: agent.address,
            token: agent.token,
            name: None,
            concurrency: None,
            memory_mb: None,
            wasm_only: false,
            containers_only: false,
            labels: vec!["desktop".into()],
            taints: Vec::new(),
            key_file: Some(self.key_file()),
            work_dir: Some(self.dir.join("work")),
            control: control.clone(),
        };

        thread::spawn(move || {
            if let Err(error) = synapse_agent::run(config) {
                synapse_telemetry::failed("agent", error.as_ref());
                watched.fail(format!("{error:#}"));
            }
        });

        Active::Agent(control)
    }

    /// The address the dashboard reads from.
    pub fn upstream(&self) -> Option<String> {
        match &self.active {
            Active::Nothing => None,
            Active::Server(server) => Some(format!("http://127.0.0.1:{}", server.port)),
            Active::Agent(_) => self.settings.agent.as_ref().map(|agent| agent.address.clone()),
        }
    }

    pub fn state(&self) -> State {
        let (mode, token, agent) = match &self.active {
            Active::Nothing => (None, None, None),
            Active::Server(_) => (Some(Mode::Server), self.settings.server.as_ref().map(|server| server.token.clone()), None),
            Active::Agent(control) => {
                let status = control.status();
                let agent = self.settings.agent.as_ref();
                let token = agent.map(|agent| agent.token.clone()).filter(|token| cluster::valid_admin(token));

                (
                    Some(Mode::Agent),
                    token.or_else(|| agent.and_then(|agent| agent.session.clone())),
                    Some(AgentState {
                        joined: status.joined,
                        revoked: status.revoked,
                        running: status.running,
                        completed: status.completed,
                        failed: status.failed,
                        message: if status.revoked { REVOKED.into() } else { status.message },
                    }),
                )
            }
        };

        State {
            mode,
            cluster: self.settings.server.as_ref().map(|server| ClusterState {
                email: server.email.clone(),
            }),
            signed_in: token.as_deref().is_some_and(cluster::valid_session),
            addresses: self.reach.addresses(),
            shared: mode == Some(Mode::Server) && self.settings.server.as_ref().is_some_and(|server| server.shared),
            remote_install: !self.settings.no_remote_install,
            token,
            error: self.failure(),
            agent,
        }
    }
}
