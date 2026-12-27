use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use anyhow::{anyhow, bail, Context, Result};
use reqwest::Url;
use serde::Serialize;
use synapse_agent::{Config, Control};
use synapse_protocol::cluster;
use tokio::sync::oneshot;

use crate::settings::{Agent, Mode, Server, Settings};

type Failure = Arc<Mutex<String>>;

struct RunningServer {
    port: u16,
    stop: oneshot::Sender<()>,
    thread: JoinHandle<()>,
}

enum Active {
    Nothing,
    Server(RunningServer),
    Agent(Arc<Control>),
}

/// What this machine does now, and the settings that bring it back after a restart.
pub struct Session {
    dir: PathBuf,
    port: u16,
    settings: Settings,
    active: Active,
    failure: Failure,
}

#[derive(Serialize)]
pub struct AgentState {
    joined: bool,
    running: usize,
    completed: u64,
    failed: u64,
    message: String,
}

#[derive(Serialize)]
pub struct State {
    mode: Option<Mode>,
    address: String,
    shared: bool,
    token: Option<String>,
    error: String,
    agent: Option<AgentState>,
}

fn set(failure: &Failure, message: String) {
    *failure.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = message;
}

fn lan_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;

    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(address) if !address.is_unspecified() => Some(address),
        _ => None,
    }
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

impl Session {
    pub fn open(dir: PathBuf, port: u16) -> Self {
        let _ = std::fs::remove_dir_all(dir.join("work"));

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
        };

        if let Err(error) = session.resume() {
            set(&session.failure, format!("{error:#}"));
        }

        session
    }

    fn resume(&mut self) -> Result<()> {
        match (self.settings.mode, &self.settings.server, &self.settings.agent) {
            (Some(Mode::Server), Some(server), _) => self.active = self.launch_server(server.shared)?,
            (Some(Mode::Agent), _, Some(agent)) => self.active = self.launch_agent(agent.clone()),
            _ => {}
        }

        Ok(())
    }

    pub fn start_server(&mut self, shared: bool) -> Result<()> {
        self.close();

        let token = match self.settings.server.take() {
            Some(server) => server.token,
            None => cluster::create_token(),
        };

        self.settings.server = Some(Server { token, shared });
        self.settings.save(&self.dir)?;
        self.active = self.launch_server(shared)?;
        self.settings.mode = Some(Mode::Server);

        self.settings.save(&self.dir)
    }

    pub fn join(&mut self, address: &str, token: &str) -> Result<()> {
        let address = server_address(address)?;
        let token = token.trim().to_string();

        if !cluster::valid_join(&token) && !cluster::valid_admin(&token) {
            bail!("this is not a cluster token");
        }

        self.close();

        let agent = Agent { address, token };

        self.settings.agent = Some(agent.clone());
        self.settings.mode = Some(Mode::Agent);
        self.settings.save(&self.dir)?;
        self.active = self.launch_agent(agent);

        Ok(())
    }

    /// Stops the work and asks for a mode again. The cluster of the local server keeps its token.
    pub fn leave(&mut self) -> Result<()> {
        self.close();
        self.settings.mode = None;
        self.settings.agent = None;

        self.settings.save(&self.dir)
    }

    pub fn close(&mut self) {
        set(&self.failure, String::new());

        match std::mem::replace(&mut self.active, Active::Nothing) {
            Active::Nothing => {}
            Active::Agent(control) => control.stop(),
            Active::Server(server) => {
                let _ = server.stop.send(());
                let _ = server.thread.join();
            }
        }
    }

    fn launch_server(&self, shared: bool) -> Result<Active> {
        let host = if shared {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        let listener = TcpListener::bind((host, self.port))
            .with_context(|| format!("could not open port {}; another server may be using it", self.port))?;
        let port = listener.local_addr()?.port();

        listener.set_nonblocking(true)?;

        let runtime = tokio::runtime::Runtime::new()?;
        let (stop, stopped) = oneshot::channel();
        let failure = self.failure.clone();
        let options = synapse_server::Options {
            registry: Some(self.dir.join("nodes.json")),
            ..Default::default()
        };

        let thread = thread::spawn(move || {
            let served = runtime.block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener)?;

                synapse_server::serve_until(listener, options, stopped).await
            });

            if let Err(error) = served {
                set(&failure, format!("the server stopped: {error}"));
            }
        });

        Ok(Active::Server(RunningServer { port, stop, thread }))
    }

    fn launch_agent(&self, agent: Agent) -> Active {
        let control = Arc::new(Control::default());
        let watched = control.clone();
        let config = Config {
            server: agent.address,
            token: agent.token,
            name: None,
            concurrency: None,
            memory_mb: None,
            allow_shell: false,
            labels: vec!["desktop".into()],
            taints: Vec::new(),
            key_file: Some(self.dir.join("node.key")),
            work_dir: Some(self.dir.join("work")),
            control: control.clone(),
        };

        thread::spawn(move || {
            if let Err(error) = synapse_agent::run(config) {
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

    /// The address other machines use to join.
    pub fn address(&self) -> String {
        let shared = self.settings.server.as_ref().is_some_and(|server| server.shared);

        match (&self.active, lan_address()) {
            (Active::Server(server), Some(address)) if shared => format!("http://{address}:{}", server.port),
            _ => self.upstream().unwrap_or_default(),
        }
    }

    pub fn state(&self) -> State {
        let (mode, token, agent) = match &self.active {
            Active::Nothing => (None, None, None),
            Active::Server(_) => (
                Some(Mode::Server),
                self.settings.server.as_ref().map(|server| server.token.clone()),
                None,
            ),
            Active::Agent(control) => {
                let status = control.status();
                let token = self.settings.agent.as_ref().map(|agent| agent.token.clone());

                (
                    Some(Mode::Agent),
                    token.filter(|token| cluster::valid_admin(token)),
                    Some(AgentState {
                        joined: status.joined,
                        running: status.running,
                        completed: status.completed,
                        failed: status.failed,
                        message: status.message,
                    }),
                )
            }
        };

        State {
            mode,
            address: self.address(),
            shared: mode == Some(Mode::Server) && self.settings.server.as_ref().is_some_and(|server| server.shared),
            token,
            error: self
                .failure
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
            agent,
        }
    }
}
