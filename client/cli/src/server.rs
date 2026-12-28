use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use synapse_protocol::{Client, Credentials, GRACE_SECS};
use synapse_server::{local_key_file, Limits, Mail, Smtp, Storage, MIB};

use crate::account::{new_password, valid_email};

const METRICS_TOKEN: usize = 16;
const DEFAULT_PORT: u16 = 7878;
const SMTP_PORT: u16 = 587;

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
            ..Self::default()
        }
    }
}

#[derive(Args)]
pub struct ServerArgs {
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

    /// Where the other servers of the same PostgreSQL state reach this one, such as http://10.0.0.2:7878. With it several servers
    /// share the state. Without it only one server uses the state
    #[arg(long, env = "SYNAPSE_PEER_ADDRESS")]
    peer_address: Option<String>,

    #[command(flatten)]
    limits: ServerLimits,
}

pub fn run(args: ServerArgs) -> Result<()> {
    let ServerArgs {
        bind,
        nodes_file,
        state,
        database_url,
        database_ca,
        hosts,
        metrics_token,
        peer_address,
        limits,
    } = args;

    let metrics_token = metrics_token.filter(|token| !token.is_empty());

    if metrics_token.as_ref().is_some_and(|token| token.len() < METRICS_TOKEN) {
        bail!("the metrics token needs at least {METRICS_TOKEN} characters");
    }

    let home = std::env::home_dir().map(|home| home.join(".synapse"));
    let storage = storage(database_url, state, home.as_deref())?;
    let registry = nodes_file.or_else(|| home.as_ref().map(|home| home.join("nodes.json")));
    let mail = mail(|name| std::env::var(name).ok())?;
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
            peer_address: peer_address.filter(|address| !address.is_empty()),
        },
    ));
    served.inspect_err(|error| synapse_telemetry::failed("server", error))?;

    Ok(())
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

fn port(server: &str) -> u16 {
    server.trim_end_matches('/').rsplit(':').next().and_then(|port| port.parse().ok()).unwrap_or(DEFAULT_PORT)
}

pub fn reset(server: &str, email: String, key_file: Option<PathBuf>) -> Result<()> {
    let email = valid_email(&email)?;

    let file = match key_file {
        Some(file) => file,
        None => {
            let home = std::env::home_dir().ok_or_else(|| anyhow!("no home directory, pass --key-file"))?;

            local_key_file(&home.join(".synapse"), port(server))
        }
    };

    let key = fs::read_to_string(&file)
        .with_context(|| format!("could not read {}: run this on the machine of the server, as its user", file.display()))?;

    let password = new_password()?;

    Client::new(server, "")?.reset_password(key.trim(), &Credentials { email, password })?;
    println!("the password was changed and every session ended");

    Ok(())
}

/// The mail server in the environment, or nothing when none is set.
pub fn mail(read: impl Fn(&str) -> Option<String>) -> Result<Option<Mail>> {
    let get = |name: &str| read(name).filter(|value| !value.is_empty());
    let need = |name: &str| get(name).ok_or_else(|| anyhow!("SYNAPSE_SMTP_HOST is set, so {name} is needed too"));

    let Some(host) = get("SYNAPSE_SMTP_HOST") else {
        return Ok(None);
    };

    let login = match (get("SYNAPSE_SMTP_USER"), get("SYNAPSE_SMTP_PASSWORD")) {
        (Some(user), Some(password)) => Some((user, password)),
        (None, None) => None,
        _ => bail!("SYNAPSE_SMTP_USER and SYNAPSE_SMTP_PASSWORD go together"),
    };

    let smtp = Smtp {
        host,
        port: match get("SYNAPSE_SMTP_PORT") {
            Some(port) => port.parse().context("SYNAPSE_SMTP_PORT is not a port")?,
            None => SMTP_PORT,
        },
        login,
        from: need("SYNAPSE_SMTP_FROM")?,
    };

    Mail::smtp(&need("SYNAPSE_DASHBOARD_URL")?, smtp).map(Some).map_err(|error| anyhow!(error))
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

    fn configured(values: &[(&str, &str)]) -> Result<bool> {
        let read = |name: &str| values.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string());

        mail(read).map(|mail| mail.is_some())
    }

    #[test]
    fn the_mail_server_is_complete_or_absent() {
        let host = ("SYNAPSE_SMTP_HOST", "smtp.example.com");
        let from = ("SYNAPSE_SMTP_FROM", "Synapse <synapse@example.com>");
        let dashboard = ("SYNAPSE_DASHBOARD_URL", "https://synapse.example.com");

        assert!(!configured(&[]).unwrap());
        assert!(!configured(&[("SYNAPSE_SMTP_HOST", "")]).unwrap());
        assert!(configured(&[host, from, dashboard]).unwrap());
        assert!(configured(&[host, from]).is_err());
        assert!(configured(&[host, dashboard]).is_err());
        assert!(configured(&[host, from, dashboard, ("SYNAPSE_SMTP_USER", "ana")]).is_err());
        assert!(configured(&[host, from, dashboard, ("SYNAPSE_SMTP_PORT", "mail")]).is_err());
    }

    #[test]
    fn the_key_file_follows_the_port_of_the_server() {
        assert_eq!(port("http://127.0.0.1:9000/"), 9000);
        assert_eq!(port("http://127.0.0.1"), DEFAULT_PORT);
    }
}
