#![allow(dead_code)]

pub mod door;
pub mod machine;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use synapse_protocol::identity::{self, Identity};
use synapse_protocol::{cluster, Assignment, Client, Completion, Credentials, LimitsSpec, NewTask, RegisterRequest, Rejected};
use synapse_server::{Limits, Options, Storage};
use tokio::sync::oneshot;

static SCHEMAS: AtomicUsize = AtomicUsize::new(0);
static FILES: AtomicUsize = AtomicUsize::new(0);
static KEYS: AtomicUsize = AtomicUsize::new(0);

pub fn email() -> String {
    format!("owner-{}@example.com", identity::create_nonce())
}

pub const PASSWORD: &str = "correct horse battery";
/// The time that a heartbeat of a test may take.
pub const BEAT: Duration = Duration::from_secs(10);

pub fn credentials(email: &str) -> Credentials {
    Credentials {
        email: email.into(),
        password: PASSWORD.into(),
    }
}

pub fn admin(base: &str) -> Client {
    let client = Client::new(base, &cluster::create_token()).unwrap();

    client.create_cluster(&credentials(&email())).unwrap();

    client
}

pub fn node(base: &str, join: &str) -> Client {
    let number = KEYS.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("synapse-test-{}-{number}.key", std::process::id()));
    let identity = Identity::load_or_create(&path).unwrap();

    std::fs::remove_file(path).unwrap();

    Client::new(base, join).unwrap().with_identity(identity)
}

pub fn enroll(client: &Client, name: &str) -> String {
    client.register(&machine(name)).unwrap().agent_id
}

pub fn machine(name: &str) -> RegisterRequest {
    RegisterRequest {
        name: name.into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        cpus: 1,
        memory_mb: 1024,
        shell: true,
        ..RegisterRequest::default()
    }
}

pub fn agent(base: &str, owner: &Client) -> (Client, String) {
    let client = node(base, &cluster::join_token(owner.token()));
    let id = enroll(&client, "node");

    (client, id)
}

pub fn spec(job: &str, module_sha: &str) -> NewTask {
    NewTask {
        job_id: job.into(),
        module_sha: module_sha.into(),
        args: Vec::new(),
        input_names: vec!["in.txt".into()],
        limits: LimitsSpec {
            memory_mb: 1,
            fuel: 1,
            timeout_secs: 1,
        },
        ..NewTask::default()
    }
}

pub fn joined(base: &str, owner: &Client, machine: &RegisterRequest) -> (Client, String) {
    let client = node(base, &cluster::join_token(owner.token()));
    let id = client.register(machine).unwrap().agent_id;

    (client, id)
}

pub fn sized(owner: &Client, job: &str, memory_mb: u64) -> NewTask {
    let sha = owner.put_module(b"module".to_vec()).unwrap().sha;

    NewTask {
        input_names: Vec::new(),
        limits: LimitsSpec {
            memory_mb,
            fuel: 1,
            timeout_secs: 1,
        },
        ..spec(job, &sha)
    }
}

pub fn reason(result: anyhow::Result<impl Sized>) -> String {
    format!("{:#}", result.err().expect("a refusal"))
}

pub fn submit(owner: &Client, job: &str, secret: &[u8]) -> (u64, String) {
    let sha = owner.put_module(secret.to_vec()).unwrap().sha;
    let task = owner.create_task(&spec(job, &sha)).unwrap().task_id;

    owner.put_input(task, "in.txt", secret.to_vec()).unwrap();
    owner.ready(task).unwrap();

    (task, sha)
}

pub fn finish(client: &Client, id: &str, assignment: &Assignment) -> anyhow::Result<()> {
    report(client, id, assignment, true)
}

pub fn report(client: &Client, id: &str, assignment: &Assignment, completed: bool) -> anyhow::Result<()> {
    client.complete(
        assignment.task_id,
        &Completion {
            agent_id: id.into(),
            attempt_id: assignment.attempt_id,
            outcome: if completed { "Completed" } else { "Trapped" }.into(),
            completed,
            fuel_used: 0,
            elapsed_ms: 1,
        },
    )
}

pub fn status<T>(result: anyhow::Result<T>) -> u16 {
    match result {
        Ok(_) => 200,
        Err(error) => error.downcast_ref::<Rejected>().expect("a server answer").status.as_u16(),
    }
}

pub struct Server {
    pub base: String,
    stop: Option<oneshot::Sender<()>>,
    kill: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<std::io::Result<()>>>,
}

impl Server {
    pub fn start(storage: Storage, limits: Limits) -> Self {
        Self::with(Options {
            storage,
            limits,
            ..Options::default()
        })
    }

    pub fn with(options: Options) -> Self {
        Self::at("127.0.0.1:0", options)
    }

    /// Takes the place of a server that ended, at the same address.
    pub fn at(address: &str, options: Options) -> Self {
        let address = address.to_string();
        let (send, receive) = mpsc::channel();
        let (stop, stopped) = oneshot::channel();
        let (kill, killed) = oneshot::channel();

        let thread = std::thread::spawn(move || {
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let listener = tokio::net::TcpListener::bind(address).await.unwrap();
                send.send(listener.local_addr().unwrap()).unwrap();

                tokio::select! {
                    served = synapse_server::serve_until(listener, options, stopped) => served,
                    Ok(()) = killed => Ok(()),
                }
            })
        });

        Self {
            base: format!("http://{}", receive.recv().unwrap()),
            stop: Some(stop),
            kill: Some(kill),
            thread: Some(thread),
        }
    }

    pub fn wait(mut self) -> std::io::Result<()> {
        self.thread.take().unwrap().join().unwrap()
    }

    pub fn stop(mut self) {
        self.stop.take().unwrap().send(()).unwrap();
        self.wait().unwrap();
    }

    pub fn kill(mut self) {
        self.kill.take().unwrap().send(()).unwrap();
        self.wait().unwrap();
    }
}

fn query_postgres(url: &str, sql: &str) -> Vec<String> {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let (client, connection) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.unwrap();
        tokio::spawn(connection);

        let messages = client.simple_query(sql).await.unwrap();

        messages
            .into_iter()
            .filter_map(|message| match message {
                tokio_postgres::SimpleQueryMessage::Row(row) => row.get(0).map(str::to_string),
                _ => None,
            })
            .collect()
    })
}

fn query_sqlite(path: &Path, sql: &str) -> Vec<String> {
    let connection = rusqlite::Connection::open(path).unwrap();
    let mut statement = connection.prepare(sql).unwrap();
    let rows = statement.query_map([], |row| row.get::<_, i64>(0)).unwrap();

    rows.map(|row| row.unwrap().to_string()).collect()
}

pub fn query(storage: &Storage, sql: &str) -> Vec<String> {
    match storage {
        Storage::Memory => Vec::new(),
        Storage::Sqlite(path) => query_sqlite(path, sql),
        Storage::Postgres(url) => query_postgres(url, sql),
    }
}

/// An empty schema in the database of `SYNAPSE_TEST_DATABASE_URL`, or nothing when it is not set.
pub fn postgres() -> Option<Storage> {
    let url = std::env::var("SYNAPSE_TEST_DATABASE_URL").ok()?;
    let number = SCHEMAS.fetch_add(1, Ordering::Relaxed);
    let schema = format!("test_{}_{number}", std::process::id());

    query_postgres(&url, &format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}"));

    let separator = if url.contains('?') { '&' } else { '?' };

    Some(Storage::Postgres(format!("{url}{separator}options=-c%20search_path%3D{schema}")))
}

pub fn sqlite() -> Storage {
    let number = FILES.fetch_add(1, Ordering::Relaxed);
    let name = format!("state-{}-{number}.db", std::process::id());

    Storage::Sqlite(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name))
}

/// PostgreSQL when `SYNAPSE_TEST_DATABASE_URL` is set, or a SQLite file.
pub fn database() -> Storage {
    postgres().unwrap_or_else(sqlite)
}

pub fn start(limits: Limits) -> String {
    Server::start(postgres().unwrap_or_default(), limits).base.clone()
}
