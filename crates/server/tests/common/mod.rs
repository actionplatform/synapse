#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use synapse_protocol::identity::Identity;
use synapse_protocol::{cluster, Assignment, Client, Completion, LimitsSpec, NewTask, RegisterRequest, Rejected};
use synapse_server::{Limits, Options};
use tokio::sync::oneshot;

static SCHEMAS: AtomicUsize = AtomicUsize::new(0);
static KEYS: AtomicUsize = AtomicUsize::new(0);

pub fn admin(base: &str) -> Client {
    Client::new(base, &cluster::create_token()).unwrap()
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
        labels: Vec::new(),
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
        command: None,
        runs_on: Vec::new(),
        image: None,
        shell: None,
        env: Default::default(),
        wait_for_node: false,
        validate: false,
        retries: None,
    }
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
    pub fn start(database: Option<String>, limits: Limits) -> Self {
        Self::with(Options {
            database,
            limits,
            ..Options::default()
        })
    }

    pub fn with(options: Options) -> Self {
        let (send, receive) = mpsc::channel();
        let (stop, stopped) = oneshot::channel();
        let (kill, killed) = oneshot::channel();

        let thread = std::thread::spawn(move || {
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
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

pub fn query(url: &str, sql: &str) -> Vec<Option<String>> {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let (client, connection) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.unwrap();
        tokio::spawn(connection);

        let messages = client.simple_query(sql).await.unwrap();

        messages
            .into_iter()
            .filter_map(|message| match message {
                tokio_postgres::SimpleQueryMessage::Row(row) => Some(row.get(0).map(str::to_string)),
                _ => None,
            })
            .collect()
    })
}

/// An empty schema in the database of `SYNAPSE_TEST_DATABASE_URL`, or nothing when it is not set.
pub fn database() -> Option<String> {
    let url = std::env::var("SYNAPSE_TEST_DATABASE_URL").ok()?;
    let number = SCHEMAS.fetch_add(1, Ordering::Relaxed);
    let schema = format!("test_{}_{number}", std::process::id());

    query(&url, &format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}"));

    let separator = if url.contains('?') { '&' } else { '?' };

    Some(format!("{url}{separator}options=-c%20search_path%3D{schema}"))
}

pub fn start(limits: Limits) -> String {
    Server::start(database(), limits).base.clone()
}
