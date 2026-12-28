mod account;
mod key;
mod parallel;
mod wait;
mod workflow;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Result};
use clap::{Args, Parser, Subcommand};
use image::{ImageBuffer, Rgb};
use synapse_agent::Control;
use synapse_core::jobs::settled;
use synapse_protocol::identity::create_nonce;
use synapse_protocol::project::safe_path;
use synapse_protocol::tools::InstallState;
use synapse_protocol::{
    cpu_millis, Client, LimitsSpec, NewTask, Rejected, TaskInfo, GRACE_SECS, MAX_RETRIES, NODE_PREFIX, SHELLS,
};
use synapse_server::{Limits, Storage, MIB};

use crate::wait::{patient, Backoff};

const METRICS_TOKEN: usize = 16;
const DETAILS_AT_ONCE: usize = 4;
const LOCAL_SERVER: &str = "http://127.0.0.1:7878";
const SENTRY_DSN: Option<&str> = option_env!("SYNAPSE_SENTRY_DSN");

#[derive(Parser)]
#[command(name = "synapse", version, about = "Synapse distributed processing")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone)]
struct Connection {
    #[arg(long, env = "SYNAPSE_SERVER", default_value = LOCAL_SERVER)]
    server: String,

    #[arg(long, env = "SYNAPSE_TOKEN")]
    token: String,
}

#[derive(Args, Clone)]
struct ServerLimits {
    /// Largest file in one request
    #[arg(long, env = "SYNAPSE_MAX_UPLOAD_MB", default_value_t = 64)]
    max_upload_mb: u64,

    /// Requests being received at the same time, all clusters together
    #[arg(long, env = "SYNAPSE_MAX_INFLIGHT_MB", default_value_t = 256)]
    max_inflight_mb: u64,

    /// Modules, inputs and results kept for one cluster
    #[arg(long, env = "SYNAPSE_MAX_CLUSTER_MB", default_value_t = 256)]
    max_cluster_mb: u64,

    /// Modules, inputs and results kept for all clusters
    #[arg(long, env = "SYNAPSE_MAX_TOTAL_MB", default_value_t = 1024)]
    max_total_mb: u64,

    #[arg(long, env = "SYNAPSE_MAX_CLUSTER_NODES", default_value_t = 50)]
    max_cluster_nodes: usize,

    #[arg(long, env = "SYNAPSE_MAX_TOTAL_NODES", default_value_t = 2000)]
    max_total_nodes: usize,

    #[arg(long, env = "SYNAPSE_MAX_CLUSTER_JOBS", default_value_t = 100)]
    max_cluster_jobs: usize,

    #[arg(long, env = "SYNAPSE_MAX_CLUSTER_TASKS", default_value_t = 2000)]
    max_cluster_tasks: usize,

    #[arg(long, env = "SYNAPSE_MAX_TOTAL_TASKS", default_value_t = 50_000)]
    max_total_tasks: usize,

    /// Requests per minute of one public address. Zero for no limit
    #[arg(long, env = "SYNAPSE_MAX_ADDRESS_REQUESTS", default_value_t = 12_000)]
    max_address_requests: u32,

    /// Requests per minute of one cluster. Zero for no limit
    #[arg(long, env = "SYNAPSE_MAX_CLUSTER_REQUESTS", default_value_t = 60_000)]
    max_cluster_requests: u32,

    /// Connections open at the same time. Zero for no limit
    #[arg(long, env = "SYNAPSE_MAX_CONNECTIONS", default_value_t = 10_000)]
    max_connections: usize,

    /// Public addresses of the dashboards that may name their visitor, separated by commas
    #[arg(long, env = "SYNAPSE_DASHBOARD_ADDRESSES", value_delimiter = ',')]
    dashboard_addresses: Vec<IpAddr>,

    /// How long finished jobs and unused modules are kept
    #[arg(long, env = "SYNAPSE_RETENTION_HOURS", default_value_t = 24)]
    retention_hours: u64,

    /// How long a silent node keeps its tasks after their lease ends
    #[arg(long, env = "SYNAPSE_GRACE_SECS", default_value_t = GRACE_SECS)]
    grace_secs: u64,

    /// Wait before the second attempt of a failed task. It doubles on each failure
    #[arg(long, env = "SYNAPSE_RETRY_DELAY_SECS", default_value_t = 2)]
    retry_delay_secs: u64,
}

impl From<ServerLimits> for Limits {
    fn from(limits: ServerLimits) -> Self {
        Self {
            upload_bytes: limits.max_upload_mb * MIB,
            inflight_bytes: limits.max_inflight_mb * MIB,
            cluster_bytes: limits.max_cluster_mb * MIB,
            total_bytes: limits.max_total_mb * MIB,
            cluster_nodes: limits.max_cluster_nodes,
            total_nodes: limits.max_total_nodes,
            cluster_jobs: limits.max_cluster_jobs,
            cluster_tasks: limits.max_cluster_tasks,
            total_tasks: limits.max_total_tasks,
            address_requests: limits.max_address_requests,
            cluster_requests: limits.max_cluster_requests,
            connections: limits.max_connections,
            dashboards: limits.dashboard_addresses,
            retention: Duration::from_secs(limits.retention_hours * 3600),
            grace: Duration::from_secs(limits.grace_secs),
            retry_delay: Duration::from_secs(limits.retry_delay_secs),
        }
    }
}

#[derive(Args)]
struct SubmitArgs {
    #[command(flatten)]
    connection: Connection,

    #[arg(long)]
    module: PathBuf,

    #[arg(long)]
    input: PathBuf,

    #[arg(long)]
    out: PathBuf,

    #[arg(long, default_value_t = 4)]
    batch: usize,

    #[arg(long, default_value = "image-resize /in /out 256")]
    args: String,

    #[arg(long, default_value_t = 512)]
    memory_mb: u64,

    /// Run each task on more nodes until two return the same result
    #[arg(long)]
    validate: bool,

    /// Attempts of each task after the first one. The default is 2
    #[arg(long, value_parser = retries())]
    retries: Option<u32>,

    #[arg(long, default_value_t = 300)]
    timeout_secs: u64,

    /// Files sent or received at the same time
    #[arg(long, default_value_t = 4)]
    transfers: usize,
}

#[derive(Subcommand)]
enum Command {
    Server {
        #[arg(long, default_value = "0.0.0.0:7878")]
        bind: String,

        #[arg(long, env = "SYNAPSE_NODES_FILE")]
        nodes_file: Option<PathBuf>,

        /// SQLite file that keeps the state, or `memory` to lose it when the server ends. The default is ~/.synapse/synapse.db
        #[arg(long, env = "SYNAPSE_STATE")]
        state: Option<PathBuf>,

        /// PostgreSQL address that keeps the state, instead of the SQLite file
        #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
        database_url: Option<String>,

        /// PEM file with the certificates to trust for PostgreSQL. With it the connection always uses TLS
        #[arg(long, env = "SYNAPSE_DATABASE_CA")]
        database_ca: Option<PathBuf>,

        /// Names agents reach the server by, separated by commas. Without them the name in each request is trusted
        #[arg(long, env = "SYNAPSE_HOSTS", value_delimiter = ',')]
        hosts: Vec<String>,

        /// Token that opens GET /metrics, at least 16 characters. Without it nobody reads the metrics
        #[arg(long, env = "SYNAPSE_METRICS_TOKEN", hide_env_values = true)]
        metrics_token: Option<String>,

        #[command(flatten)]
        limits: ServerLimits,
    },
    /// Tell whether a server is ready, for the health check of a container
    Health {
        #[arg(long, default_value = LOCAL_SERVER)]
        server: String,
    },
    /// Create a cluster on a server and show its tokens. It asks for a password, or reads SYNAPSE_PASSWORD
    Token {
        #[arg(long, env = "SYNAPSE_SERVER", default_value = LOCAL_SERVER)]
        server: String,

        /// Email of the owner. A server accepts each email once
        #[arg(long)]
        email: String,

        /// Admin token to keep, to give an owner to a cluster that has none
        #[arg(long)]
        token: Option<String>,
    },
    /// Sign in as the owner and print a session, which works as SYNAPSE_TOKEN for 7 days
    Login {
        #[arg(long, env = "SYNAPSE_SERVER", default_value = LOCAL_SERVER)]
        server: String,

        #[arg(long)]
        email: String,
    },
    /// End the session in --token
    Logout {
        #[command(flatten)]
        connection: Connection,
    },
    /// Set the password of an owner. Run it on the machine of the server, as the same user
    ResetPassword {
        #[arg(long)]
        email: String,

        #[arg(long, default_value = LOCAL_SERVER)]
        server: String,

        /// Key that the server wrote when it started. The default is in ~/.synapse
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Show the token that agents use to join a cluster
    JoinToken {
        #[command(flatten)]
        connection: Connection,
    },
    Agent {
        #[command(flatten)]
        connection: Connection,

        #[arg(long)]
        name: Option<String>,

        #[arg(long)]
        concurrency: Option<usize>,

        /// Memory offered to tasks. Never more than the machine has
        #[arg(long)]
        memory_mb: Option<u64>,

        /// Refuse the commands that name no container image
        #[arg(long, env = "SYNAPSE_CONTAINERS_ONLY")]
        containers_only: bool,

        #[arg(long = "allow-shell", hide = true)]
        _allow_shell: bool,

        #[arg(long = "label")]
        labels: Vec<String>,

        /// Refuse the jobs that do not tolerate this name. `on-battery` counts only while the machine is not plugged in
        #[arg(long = "taint")]
        taints: Vec<String>,

        #[arg(long)]
        key_file: Option<PathBuf>,

        /// Folder for the files of the running tasks. The default is the temporary folder of the system or, when that is
        /// in memory, a folder beside the node key
        #[arg(long, env = "SYNAPSE_WORK_DIR")]
        work_dir: Option<PathBuf>,

        /// Do not let the owner of the cluster install tools on this machine
        #[arg(long, env = "SYNAPSE_NO_REMOTE_INSTALL")]
        no_remote_install: bool,

        /// Name of this device. Two agents of one device are one node, and the last to join stays. The default is the
        /// identifier the system gave to the machine
        #[arg(long)]
        device: Option<String>,
    },
    /// Run the jobs of a Synapse, GitHub Actions or Jenkins file
    Workflow {
        #[command(flatten)]
        connection: Connection,

        #[command(flatten)]
        pipeline: workflow::Pipeline,

        /// Print the id of the workflow and return, without waiting for it
        #[arg(long)]
        detach: bool,

        file: PathBuf,
    },
    /// List the recent workflows, or the stages of one
    Workflows {
        #[command(flatten)]
        connection: Connection,

        id: Option<String>,
    },
    /// Stop a workflow and its running jobs, or one job
    Cancel {
        #[command(flatten)]
        connection: Connection,

        id: String,
    },
    /// Delete the files that a finished workflow or job left on the server. The logs stay
    Free {
        #[command(flatten)]
        connection: Connection,

        id: String,
    },
    Run {
        #[command(flatten)]
        connection: Connection,

        #[arg(long, default_value_t = 3600)]
        timeout_secs: u64,

        /// Shell that runs the command. `cmd` goes to a Windows agent
        #[arg(long, value_parser = SHELLS)]
        shell: Option<String>,

        /// Container image to run the command in. The node needs Docker
        #[arg(long)]
        image: Option<String>,

        /// Attempts after a failed one, or after one lost with its node
        #[arg(long, value_parser = retries())]
        retries: Option<u32>,

        /// CPUs to reserve, such as 0.5 or 2
        #[arg(long, value_parser = cpus, default_value = "0")]
        cpu: u64,

        /// Memory to reserve
        #[arg(long, default_value_t = 0)]
        memory_mb: u64,

        /// Free disk the node must have when the command starts
        #[arg(long, default_value_t = 0)]
        disk_mb: u64,

        /// Label the node must have, or `node:<name>`
        #[arg(long)]
        runs_on: Vec<String>,

        /// Label the node must not have, `node:<name>` or `on-battery`
        #[arg(long)]
        avoid: Vec<String>,

        /// Taint of a node to ignore
        #[arg(long = "tolerate")]
        tolerates: Vec<String>,

        /// Tool the node must have, such as `go` or `node`
        #[arg(long)]
        requires: Vec<String>,

        #[arg(required = true, trailing_var_arg = true)]
        line: Vec<String>,
    },
    Nodes {
        #[command(flatten)]
        connection: Connection,
    },
    /// Install a tool of the catalog on a node, with winget or apt. Only the owner of the cluster may
    Install {
        #[command(flatten)]
        connection: Connection,

        /// Key of the node, as `synapse nodes` shows it
        key: String,

        /// Name of the tool, such as `go`
        tool: String,

        /// Return without waiting for the end
        #[arg(long)]
        detach: bool,
    },
    Revoke {
        #[command(flatten)]
        connection: Connection,

        key: String,
    },
    /// Manage the keys that let applications use the cluster within limits
    #[command(subcommand)]
    Key(key::Key),
    /// Show the events of the tasks of a job and why the pending ones wait
    Describe {
        #[command(flatten)]
        connection: Connection,

        job_id: String,
    },
    /// Give no new task to a node, and let it finish the ones it has
    Drain {
        #[command(flatten)]
        connection: Connection,

        key: String,
    },
    /// Give tasks again to a drained node
    Resume {
        #[command(flatten)]
        connection: Connection,

        key: String,
    },
    /// Queue a quarantined task again
    Release {
        #[command(flatten)]
        connection: Connection,

        task_id: u64,
    },
    GenImages {
        #[arg(long)]
        out: PathBuf,

        #[arg(long, default_value_t = 32)]
        count: usize,

        #[arg(long, default_value_t = 1600)]
        width: u32,

        #[arg(long, default_value_t = 1200)]
        height: u32,
    },
    Submit(SubmitArgs),
}

fn retries() -> clap::builder::RangedI64ValueParser<u32> {
    clap::value_parser!(u32).range(0..=i64::from(MAX_RETRIES))
}

fn cpus(text: &str) -> Result<u64> {
    cpu_millis(text.parse()?)
}

fn storage(database_url: Option<String>, state: Option<PathBuf>, home: Option<&Path>) -> Result<Storage> {
    if let Some(url) = database_url.filter(|url| !url.is_empty()) {
        return Ok(Storage::Postgres(url));
    }

    match state.filter(|state| !state.as_os_str().is_empty()) {
        Some(state) if state.as_os_str() == "memory" => Ok(Storage::Memory),
        Some(file) => Ok(Storage::Sqlite(file)),
        None => match home {
            Some(home) => Ok(Storage::Sqlite(home.join("synapse.db"))),
            None => bail!("there is no home directory: choose where to keep the state with --state"),
        },
    }
}

fn control(device: Option<String>, remote_install: bool) -> Arc<Control> {
    let control = Arc::new(Control::default());
    control.set_remote_install(remote_install);

    if let Some(device) = device {
        control.set_device(device);
    }

    control
}

/// The server reports only to the project its operator names. The other commands report to the project of the release.
fn telemetry(command: &Command) -> Option<synapse_telemetry::Guard> {
    let version = env!("CARGO_PKG_VERSION");

    if matches!(command, Command::Server { .. }) {
        return synapse_telemetry::server(std::env::var("SENTRY_DSN").ok(), version);
    }

    synapse_telemetry::client(SENTRY_DSN, "synapse-cli", version)
}

fn main() -> Result<()> {
    let command = Cli::parse().command;
    let _telemetry = telemetry(&command);

    if matches!(command, Command::Server { .. } | Command::Agent { .. }) {
        synapse_telemetry::log();
    }

    match command {
        Command::Server {
            bind,
            nodes_file,
            state,
            database_url,
            database_ca,
            hosts,
            metrics_token,
            limits,
        } => {
            let metrics_token = metrics_token.filter(|token| !token.is_empty());

            if metrics_token.as_ref().is_some_and(|token| token.len() < METRICS_TOKEN) {
                bail!("the metrics token needs at least {METRICS_TOKEN} characters");
            }

            let home = std::env::home_dir().map(|home| home.join(".synapse"));
            let storage = storage(database_url, state, home.as_deref())?;
            let registry = nodes_file.or_else(|| home.as_ref().map(|home| home.join("nodes.json")));
            let mail = account::mail(|name| std::env::var(name).ok())?;
            let runtime = tokio::runtime::Runtime::new()?;
            let served = runtime.block_on(synapse_server::serve(
                &bind,
                synapse_server::Options {
                    registry,
                    storage,
                    database_ca,
                    hosts: hosts.into_iter().filter(|host| !host.is_empty()).collect(),
                    limits: limits.into(),
                    mail,
                    local_keys: home,
                    cluster: None,
                    metrics_token,
                },
            ));
            served.inspect_err(|error| synapse_telemetry::failed("server", error))?;

            Ok(())
        }
        Command::Health { server } => synapse_protocol::ready(&server),
        Command::Token {
            server,
            email,
            token,
        } => account::create(&server, email, token),
        Command::Login { server, email } => account::sign_in(&server, email),
        Command::Logout { connection } => {
            Client::new(&connection.server, &connection.token)?.sign_out()?;
            println!("signed out");

            Ok(())
        }
        Command::ResetPassword {
            email,
            server,
            key_file,
        } => account::reset(&server, email, key_file),
        Command::JoinToken { connection } => account::join_token(&connection.server, &connection.token),
        Command::Agent {
            connection,
            name,
            concurrency,
            memory_mb,
            containers_only,
            _allow_shell: _,
            labels,
            taints,
            key_file,
            work_dir,
            no_remote_install,
            device,
        } => {
            let control = control(device, !no_remote_install);

            synapse_agent::stop_on_signal(control.clone())?;

            synapse_agent::run(synapse_agent::Config {
                server: connection.server,
                token: connection.token,
                name,
                concurrency,
                memory_mb,
                wasm_only: false,
                containers_only,
                labels,
                taints,
                key_file,
                work_dir,
                control,
            })
            .inspect_err(|error| synapse_telemetry::failed("agent", error.as_ref()))
        }
        Command::Revoke { connection, key } => {
            Client::new(&connection.server, &connection.token)?.revoke(&key)?;
            println!("revoked {key}");

            Ok(())
        }
        Command::Key(key) => key::run(key),
        Command::Describe { connection, job_id } => describe(&connection, &job_id),
        Command::Drain { connection, key } => {
            Client::new(&connection.server, &connection.token)?.drain(&key)?;
            println!("draining {key}: it finishes its tasks and takes no new one");

            Ok(())
        }
        Command::Resume { connection, key } => {
            Client::new(&connection.server, &connection.token)?.resume(&key)?;
            println!("resumed {key}");

            Ok(())
        }
        Command::Release {
            connection,
            task_id,
        } => {
            Client::new(&connection.server, &connection.token)?.release(task_id)?;
            println!("released task {task_id}");

            Ok(())
        }
        Command::Workflow {
            connection,
            pipeline,
            detach,
            file,
        } => workflow::run(&Client::new(&connection.server, &connection.token)?, &file, pipeline, detach),
        Command::Workflows { connection, id } => {
            let client = Client::new(&connection.server, &connection.token)?;

            match id {
                Some(id) => workflow::show(&client, &id),
                None => workflow::list(&client),
            }
        }
        Command::Cancel { connection, id } => {
            let client = Client::new(&connection.server, &connection.token)?;

            match client.cancel_workflow(&id) {
                Err(error) if unknown(&error) => client.cancel_job(&id)?,
                answer => answer?,
            }

            println!("cancelled {id}");

            Ok(())
        }
        Command::Free { connection, id } => {
            let client = Client::new(&connection.server, &connection.token)?;

            let freed = match client.free_workflow(&id) {
                Err(error) if unknown(&error) => client.free_job(&id)?,
                answer => answer?,
            };

            println!("freed {} MB of {id}", freed.freed_bytes.div_ceil(1 << 20));

            Ok(())
        }
        Command::Run {
            connection,
            timeout_secs,
            shell,
            image,
            retries,
            cpu,
            memory_mb,
            disk_mb,
            mut runs_on,
            avoid,
            tolerates,
            requires,
            line,
        } => {
            if shell.as_deref() == Some("cmd") {
                runs_on.push("windows".into());
            }

            run_command(
                &connection,
                NewTask {
                    command: Some(line.join(" ")),
                    runs_on,
                    avoid,
                    tolerates,
                    requires,
                    shell,
                    image,
                    retries,
                    cpu_millis: cpu,
                    disk_mb,
                    limits: LimitsSpec {
                        memory_mb,
                        fuel: 0,
                        timeout_secs,
                    },
                    ..NewTask::default()
                },
            )
        }
        Command::Nodes { connection } => nodes(&connection),
        Command::Install {
            connection,
            key,
            tool,
            detach,
        } => install(&Client::new(&connection.server, &connection.token)?, &key, &tool, detach),
        Command::GenImages {
            out,
            count,
            width,
            height,
        } => gen_images(&out, count, width, height),
        Command::Submit(options) => submit(&options),
    }
}

fn unknown(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|rejected| rejected.status.as_u16() == 404)
}

/// Warns that the storage of the cluster is almost full.
fn warn_storage(left: Option<u64>) {
    if let Some(left) = left {
        eprintln!("the storage of the cluster is almost full, {} MB left: `synapse free <id>` deletes old files", left >> 20);
    }
}

fn nodes(connection: &Connection) -> Result<()> {
    let client = Client::new(&connection.server, &connection.token)?;
    let list = client.nodes()?;

    println!(
        "{:<6} {:<12} {:<18} {:<8} {:<8} {:>4} {:>8}  {:<8} {:>5} {:>5} {:>5}",
        "ID", "KEY", "NAME", "OS", "ARCH", "CPU", "RAM(MB)", "STATE", "RUN", "DONE", "WRONG"
    );

    for node in list {
        let state = match (node.drained, node.running) {
            (false, _) => node.state.as_str(),
            (true, 0) => "drained",
            (true, _) => "draining",
        };
        let wrong: u64 = node.reputation.iter().map(|module| module.invalid).sum();

        println!(
            "{:<6} {:<12} {:<18} {:<8} {:<8} {:>4} {:>8}  {:<8} {:>5} {:>5} {:>5}",
            node.agent_id,
            node.key,
            node.name,
            node.os,
            node.arch,
            node.cpus,
            node.memory_mb,
            state,
            node.running,
            node.completed,
            wrong
        );

        if !node.tools.is_empty() {
            let tools: Vec<String> = node.tools.iter().map(|tool| format!("{} {}", tool.name, tool.version)).collect();

            println!("       tools: {}", tools.join(", "));
        }
    }

    Ok(())
}

fn install(client: &Client, key: &str, tool: &str, detach: bool) -> Result<()> {
    client.install(key, tool)?;
    println!("asked {key} to install {tool}");

    if detach {
        return Ok(());
    }

    loop {
        thread::sleep(Duration::from_secs(3));

        let nodes = patient(|| client.nodes_without_history())?;
        let install = nodes
            .iter()
            .filter(|node| node.key.starts_with(key) || key.starts_with(&node.key))
            .flat_map(|node| node.installs.iter().rev())
            .find(|install| install.tool == tool);

        let Some(install) = install else {
            bail!("the node left the cluster before the installation ended");
        };

        if install.finished() {
            println!("{}", install.log);

            if install.state == InstallState::Failed {
                bail!("the installation of {tool} failed");
            }

            println!("{tool} is installed");

            return Ok(());
        }
    }
}

fn describe(connection: &Connection, job_id: &str) -> Result<()> {
    let client = Client::new(&connection.server, &connection.token)?;
    let job = client.job(job_id)?;

    if job.tasks.is_empty() {
        bail!("no such job");
    }

    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;

    let details = parallel::each(&job.tasks, DETAILS_AT_ONCE, |task| client.task(task.task_id))?;

    for (task, detail) in job.tasks.iter().zip(details) {
        println!("task {} {}, attempts {}", task.task_id, detail.task.status, detail.task.attempts);

        for event in detail.events {
            println!(
                "  {:>6}s ago  {:<10} {:<18} {}",
                now.saturating_sub(event.at_ms) / 1000,
                event.kind,
                event.node.as_deref().unwrap_or("-"),
                event.detail.as_deref().unwrap_or_default()
            );
        }

        if let Some(secs) = detail.task.retry_in_secs {
            println!("  next attempt in {secs}s");
        }

        if detail.task.status == "pending" && detail.nodes.is_empty() {
            println!("  no node has joined the cluster");
        }

        for node in detail.nodes {
            if node.lacks.is_empty() {
                println!("  {}: can run it", node.node);
            } else {
                println!("  {} lacks {}", node.node, node.lacks.join("; "));
            }
        }
    }

    Ok(())
}

fn gen_images(out: &Path, count: usize, width: u32, height: u32) -> Result<()> {
    fs::create_dir_all(out)?;

    for index in 0..count {
        let mut state = 0x9E3779B97F4A7C15u64 ^ (index as u64 + 1).wrapping_mul(0xBF58476D1CE4E5B9);

        let image: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(width, height, |x, y| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;

            let noise = (state & 0x1F) as u8;

            Rgb([
                ((x * 255 / width) as u8).wrapping_add(noise),
                ((y * 255 / height) as u8).wrapping_add(noise),
                (((x + y) * 255 / (width + height)) as u8).wrapping_add(noise),
            ])
        });

        image.save(out.join(format!("img-{index:04}.png")))?;
    }

    println!("wrote {count} images ({width}x{height}) to {}", out.display());

    Ok(())
}

fn is_hidden(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

/// A name that two jobs sent at the same moment do not share.
fn job_name(kind: &str) -> Result<String> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();

    Ok(format!("{kind}-{time}-{}", &create_nonce()[..8]))
}

/// Where each result of the finished tasks goes. A name that several tasks return goes to a folder per task.
fn destinations<'a>(tasks: &'a [TaskInfo], out: &Path) -> Result<Vec<(u64, &'a str, PathBuf)>> {
    let results = || {
        tasks
            .iter()
            .filter(|task| task.status == "done")
            .flat_map(|task| task.outputs.iter().map(|name| (task.task_id, name.as_str())))
    };
    let mut uses: HashMap<String, usize> = HashMap::new();

    for (_, name) in results() {
        if !safe_path(name) {
            bail!("the server sent an unsafe file name {name:?}");
        }

        *uses.entry(name.to_lowercase()).or_default() += 1;
    }

    Ok(results()
        .map(|(id, name)| {
            let folder = if uses[&name.to_lowercase()] > 1 { out.join(format!("task-{id}")) } else { out.to_path_buf() };

            (id, name, folder.join(name))
        })
        .collect())
}

fn run_command(connection: &Connection, task: NewTask) -> Result<()> {
    let client = Client::new(&connection.server, &connection.token)?;
    let runs_on = &task.runs_on;

    let available =
        client.nodes_without_history()?.iter().filter(|node| node.shell && (node.state == "online" || node.state == "busy")).any(
            |node| {
                let has = |label: &String| node.labels.contains(label) || label.strip_prefix(NODE_PREFIX) == Some(&node.name);

                runs_on.iter().all(has)
            },
        );

    if !available {
        bail!("no online agent that runs commands has the labels {runs_on:?}");
    }

    let job_id = job_name("run")?;

    let task = client.create_task(&NewTask {
        job_id: job_id.clone(),
        ..task
    })?;

    client.ready(task.task_id)?;
    warn_storage(task.storage_left_bytes);

    println!("sent ({job_id}), waiting...");

    let mut backoff = Backoff::default();

    let info = loop {
        if settled(&patient(|| client.job_counts(&job_id))?, 1)? {
            break patient(|| client.job(&job_id))?;
        }

        backoff.pause();
    };

    let Some(result) = info.tasks.first() else {
        bail!("the server lost the task");
    };

    if result.outputs.iter().any(|name| name == "output.log") {
        let log = patient(|| client.get_output(result.task_id, "output.log"))?;
        print!("{}", String::from_utf8_lossy(&log));
    }

    if info.failed > 0 {
        bail!("command failed: {}", result.outcome.clone().unwrap_or_default());
    }

    Ok(())
}

fn submit(options: &SubmitArgs) -> Result<()> {
    let SubmitArgs {
        connection,
        input,
        out,
        batch,
        ..
    } = options;
    let batch = *batch;

    if batch == 0 {
        bail!("--batch must be positive");
    }

    let client = Client::new(&connection.server, &connection.token)?;

    let mut files: Vec<PathBuf> = fs::read_dir(input)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file() && !is_hidden(path))
        .collect();

    files.sort();

    if files.is_empty() {
        bail!("no files in {}", input.display());
    }

    fs::create_dir_all(out)?;

    let sent = files.len().div_ceil(batch);
    let started = Instant::now();
    let module = fs::read(&options.module)?;
    let sha = client.keep_module(&module)?;
    let job_id = job_name("job")?;
    let args: Vec<String> = options.args.split_whitespace().map(String::from).collect();

    let chunks: Vec<&[PathBuf]> = files.chunks(batch).collect();

    parallel::each(&chunks, options.transfers, |chunk| {
        let names: Vec<String> = chunk
            .iter()
            .map(|path| path.file_name().and_then(|name| name.to_str()).map(String::from).ok_or_else(|| anyhow!("bad file name")))
            .collect::<Result<_>>()?;

        let new = NewTask {
            job_id: job_id.clone(),
            module_sha: sha.clone(),
            args: args.clone(),
            input_names: names.clone(),
            validate: options.validate,
            retries: options.retries,
            limits: LimitsSpec {
                memory_mb: options.memory_mb,
                fuel: u64::MAX / 2,
                timeout_secs: options.timeout_secs,
            },
            ..NewTask::default()
        };

        let task = match client.create_task(&new) {
            Err(error) if not_uploaded(&error) => {
                client.put_module(module.clone())?;
                client.create_task(&new)?
            }
            answer => answer?,
        };

        for (path, name) in chunk.iter().zip(&names) {
            client.put_input(task.task_id, name, fs::read(path)?)?;
        }

        client.ready(task.task_id)
    })?;

    println!("submitted {} files as {} tasks of up to {} ({job_id}, module {})", files.len(), sent, batch, &sha[..12]);

    let mut backoff = Backoff::default();
    let mut ended = 0;

    let info = loop {
        let info = patient(|| client.job_counts(&job_id))?;

        print!("\r{}/{} done, {} running, {} failed   ", info.done, info.total, info.running, info.failed);

        std::io::stdout().flush()?;

        if settled(&info, sent)? {
            println!();
            break patient(|| client.job(&job_id))?;
        }

        if info.done + info.failed > ended {
            ended = info.done + info.failed;
            backoff.reset();
        }

        backoff.pause();
    };

    let mut per_agent: BTreeMap<String, (usize, u64)> = BTreeMap::new();

    for task in &info.tasks {
        if task.status != "done" {
            println!("task {} {}: {}", task.task_id, task.status, task.outcome.clone().unwrap_or_default());

            if task.quarantined {
                println!("  in quarantine: `synapse release {}` tries it again", task.task_id);
            }

            continue;
        }

        let entry = per_agent.entry(task.agent.clone().unwrap_or_else(|| "?".into())).or_default();

        entry.0 += 1;
        entry.1 += task.elapsed_ms.unwrap_or(0);
    }

    let results = destinations(&info.tasks, out)?;

    parallel::each(&results, options.transfers, |(id, name, path)| {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }

        fs::write(path, patient(|| client.get_output(*id, name))?)?;

        Ok(())
    })?;

    let wall = started.elapsed().as_secs_f64();

    println!("\n{:<20} {:>6} {:>12}", "node", "tasks", "avg task");

    for (name, (tasks, total_ms)) in &per_agent {
        println!("{:<20} {:>6} {:>10}ms", name, tasks, total_ms / (*tasks as u64).max(1));
    }

    println!("\n{} files in {}, wall {:.2}s ({:.1} img/s)", results.len(), out.display(), wall, files.len() as f64 / wall);

    if info.failed > 0 {
        bail!("{} tasks failed", info.failed);
    }

    Ok(())
}

fn not_uploaded(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|rejected| rejected.reason == "the module was not uploaded")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_goes_to_a_file_unless_told_otherwise() {
        let home = Path::new("/home/me/.synapse");
        let choose = |url: &str, state: &str| storage(Some(url.into()), Some(state.into()), Some(home)).unwrap();

        assert_eq!(choose("", ""), Storage::Sqlite(home.join("synapse.db")));
        assert_eq!(choose("", "/data/state.db"), Storage::Sqlite("/data/state.db".into()));
        assert_eq!(choose("", "memory"), Storage::Memory);
        assert_eq!(choose("postgres://db", "memory"), Storage::Postgres("postgres://db".into()));
        assert!(storage(None, None, None).is_err());
    }

    #[test]
    fn results_with_the_same_name_do_not_replace_each_other() {
        let task = |task_id, status: &str, outputs: &[&str]| TaskInfo {
            task_id,
            status: status.into(),
            attempts: 1,
            agent: None,
            elapsed_ms: None,
            outcome: None,
            outputs: outputs.iter().map(|name| name.to_string()).collect(),
            log: false,
            quarantined: false,
            retry_in_secs: None,
            results: 0,
            validated: false,
        };
        let out = Path::new("out");
        let tasks =
            [task(1, "done", &["report.txt", "a.png"]), task(2, "done", &["Report.txt", "b.png"]), task(3, "failed", &["a.png"])];
        let found = destinations(&tasks, out).unwrap();
        let paths: Vec<&Path> = found.iter().map(|(_, _, path)| path.as_path()).collect();

        assert_eq!(paths, [out.join("task-1/report.txt"), out.join("a.png"), out.join("task-2/Report.txt"), out.join("b.png")]);
        assert_eq!(destinations(&[task(1, "done", &["dist/a.whl"])], out).unwrap()[0].2, out.join("dist/a.whl"));

        for name in ["../x", "a/../../x", "/x"] {
            assert!(destinations(&[task(1, "done", &[name])], out).is_err());
        }
    }

    #[test]
    fn two_jobs_never_share_a_name() {
        assert_ne!(job_name("job").unwrap(), job_name("job").unwrap());
    }

    #[test]
    fn agent_still_accepts_the_removed_allow_shell_argument() {
        let line = ["synapse", "agent", "--server", "http://127.0.0.1:7878", "--token", "t"];

        assert!(Cli::try_parse_from(line).is_ok());
        assert!(Cli::try_parse_from(line.iter().chain(&["--allow-shell"])).is_ok());
    }

    #[test]
    fn allow_shell_is_hidden_from_the_help() {
        let mut command = <Cli as clap::CommandFactory>::command();
        let help = command.find_subcommand_mut("agent").unwrap().render_long_help().to_string();

        assert!(!help.contains("allow-shell"));
    }
}
