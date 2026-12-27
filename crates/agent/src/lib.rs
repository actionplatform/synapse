mod battery;
mod control;
mod files;
mod follow;
mod pause;
mod shell;
mod usage;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use synapse_protocol::cluster;
use synapse_protocol::identity::{safe_name, Identity};
use synapse_protocol::{
    Assignment, Client, Completion, RegisterRequest, Rejected, GRACE_SECS, HEARTBEAT_SECS, LEASE_SECS,
};
use synapse_runtime::{Limits, Module, Outcome, Runtime, TaskSpec};
use sysinfo::System;

pub use control::{Control, Status};

const RESEND_PAUSE: Duration = Duration::from_secs(3);

pub struct Config {
    pub server: String,
    pub token: String,
    pub name: Option<String>,
    pub concurrency: Option<usize>,
    pub memory_mb: Option<u64>,
    pub wasm_only: bool,
    pub labels: Vec<String>,
    pub taints: Vec<String>,
    pub key_file: Option<PathBuf>,
    pub work_dir: Option<PathBuf>,
    pub control: Arc<Control>,
}

struct Agent {
    client: Client,
    request: RegisterRequest,
    agent_id: Mutex<String>,
    registrations: Mutex<u64>,
    runtime: Runtime,
    modules: Mutex<HashMap<String, Module>>,
    work_dir: PathBuf,
    control: Arc<Control>,
}

fn slots(requested: Option<usize>) -> usize {
    requested
        .unwrap_or_else(|| thread::available_parallelism().map_or(1, |cores| cores.get()))
        .max(1)
}

/// Repeats a call that did not reach the server, for as long as the server keeps the task for a silent node.
fn insist(mut call: impl FnMut() -> Result<()>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(LEASE_SECS + GRACE_SECS);

    loop {
        let Err(error) = call() else {
            return Ok(());
        };

        if error.is::<Rejected>() || Instant::now() + RESEND_PAUSE >= deadline {
            return Err(error);
        }

        thread::sleep(RESEND_PAUSE);
    }
}

fn declared_memory(requested: Option<u64>, total: u64) -> u64 {
    requested.map_or(total, |requested| requested.min(total))
}

fn join_token(token: &str) -> Result<String> {
    if cluster::valid_join(token) {
        return Ok(token.to_string());
    }

    if cluster::valid_admin(token) {
        return Ok(cluster::join_token(token));
    }

    bail!("not a cluster token: use the join token shown by `synapse join-token` or by the web interface")
}

fn labels(config: &Config) -> Vec<String> {
    let mut labels = config.labels.clone();
    labels.push(std::env::consts::OS.into());

    if !config.wasm_only && has_docker() {
        labels.push("docker".into());
    }

    labels.sort();
    labels.dedup();

    labels
}

fn has_docker() -> bool {
    let mut command = Command::new("docker");
    shell::hide(&mut command);

    command
        .arg("version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Works until the control of `config` stops it.
pub fn run(config: Config) -> Result<()> {
    let token = join_token(&config.token)?;

    if !config.wasm_only {
        if let Err(error) = shell::posix("true") {
            eprintln!("{error:#}");
        }
    }

    let mut system = System::new();
    system.refresh_memory();

    let request = RegisterRequest {
        name: config
            .name
            .clone()
            .or_else(System::host_name)
            .unwrap_or_else(|| "agent".into()),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cpus: thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        memory_mb: declared_memory(config.memory_mb, system.total_memory() / (1024 * 1024)),
        shell: !config.wasm_only,
        labels: labels(&config),
        taints: config.taints.clone(),
        on_battery: None,
    };

    let parent = config.work_dir.clone().unwrap_or_else(std::env::temp_dir);
    fs::create_dir_all(&parent)?;

    let work_dir = files::private_dir(&parent)?;

    let key_file = match &config.key_file {
        Some(path) => path.clone(),
        None => std::env::home_dir()
            .ok_or_else(|| anyhow!("no home directory, pass --key-file"))?
            .join(".synapse")
            .join("node.key"),
    };
    let identity = Identity::load_or_create(&key_file)?;

    println!("node key {}", &identity.public_key()[..12]);

    let agent = Arc::new(Agent {
        client: Client::new(&config.server, &token)?.with_identity(identity),
        request,
        agent_id: Mutex::new(String::new()),
        registrations: Mutex::new(0),
        runtime: Runtime::new().map_err(|e| anyhow!("{e}"))?,
        modules: Mutex::new(HashMap::new()),
        work_dir,
        control: config.control.clone(),
    });

    agent.register();

    let slots = slots(config.concurrency);
    let reporter = agent.clone();

    thread::spawn(move || reporter.report_usage(slots));

    let pauses = agent.clone();

    thread::spawn(move || pauses.report_pause());

    let workers: Vec<_> = (0..slots)
        .map(|_| {
            let agent = agent.clone();
            thread::spawn(move || agent.work())
        })
        .collect();

    for worker in workers {
        let _ = worker.join();
    }

    let _ = fs::remove_dir_all(&agent.work_dir);

    Ok(())
}

impl Agent {
    fn agent_id(&self) -> String {
        self.agent_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn register(&self) {
        let mut delay = Duration::from_secs(1);

        while !self.control.signal.stopped() {
            let request = RegisterRequest {
                on_battery: battery::on_battery(),
                ..self.request.clone()
            };

            match self.client.register(&request) {
                Ok(response) => {
                    println!(
                        "registered as {} ({}, {} cpus, {} MB)",
                        response.agent_id,
                        self.request.name,
                        self.request.cpus,
                        self.request.memory_mb
                    );

                    *self
                        .agent_id
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = response.agent_id;

                    self.control.update(|status| {
                        status.joined = true;
                        status.message = String::new();
                    });

                    return;
                }
                Err(error) => {
                    self.control.fail(format!("register failed: {error:#}; retrying in {}s", delay.as_secs()));
                    thread::sleep(delay);
                    delay = (delay * 2).min(Duration::from_secs(15));
                }
            }
        }
    }

    fn registration(&self) -> u64 {
        *self
            .registrations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn register_again(&self, seen: u64) {
        let mut current = self
            .registrations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if *current == seen {
            self.register();
            *current += 1;
        }
    }

    fn work(&self) {
        while !self.control.signal.stopped() {
            if self.control.signal.paused() {
                self.control.signal.wait(Duration::from_secs(5));
                continue;
            }

            let seen = self.registration();
            let agent_id = self.agent_id();

            match self.client.next(&agent_id) {
                Ok(Some(assignment)) => {
                    let task_id = assignment.task_id;

                    self.control.update(|status| status.running += 1);

                    let result = self.execute(&assignment);

                    self.control.update(|status| {
                        status.running -= 1;

                        match result {
                            Ok(true) => status.completed += 1,
                            _ => status.failed += 1,
                        }
                    });

                    if let Err(error) = result {
                        self.control.fail(format!("task {task_id}: {error:#}"));
                    }
                }
                Ok(None) => self.control.update(|status| status.message.clear()),
                Err(error) => {
                    let unknown = error
                        .downcast_ref::<Rejected>()
                        .is_some_and(|rejected| rejected.status.as_u16() == 404);

                    if unknown {
                        self.register_again(seen);
                    } else {
                        self.control.fail(format!("poll failed: {error:#}"));
                        thread::sleep(Duration::from_secs(3));
                    }
                }
            }
        }
    }

    fn module(&self, sha: &str) -> Result<Module> {
        if let Some(module) = self
            .modules
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(sha)
        {
            return Ok(module.clone());
        }

        let bytes = self.client.get_module(sha)?;
        let module = self.runtime.compile(&bytes).map_err(|e| anyhow!("{e}"))?;

        self.modules
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(sha.to_string(), module.clone());

        Ok(module)
    }

    fn execute(&self, assignment: &Assignment) -> Result<bool> {
        let dir = self
            .work_dir
            .join(format!("{}-{}", assignment.task_id, assignment.attempt_id));
        let input = dir.join("in");
        let output = dir.join("out");

        fs::create_dir_all(&input)?;
        fs::create_dir_all(&output)?;

        let result = self.run_task(assignment, &input, &output);

        let _ = fs::remove_dir_all(&dir);

        result
    }

    fn run_command(&self, assignment: &Assignment, line: &str, output: &Path) -> Result<bool> {
        if !self.request.shell {
            bail!("shell task refused: this agent runs only WebAssembly");
        }

        let agent_id = self.agent_id();
        let task_id = assignment.task_id;
        let log = output.join(shell::LOG_NAME);

        println!("task {task_id}: running command: {line}");

        let stop = Arc::new(AtomicBool::new(false));
        let lost = Arc::new(AtomicBool::new(false));
        let beat = self.heartbeat(task_id, &agent_id, assignment.attempt_id, stop.clone(), lost.clone());

        let started = Instant::now();
        let timeout = Duration::from_secs(assignment.limits.timeout_secs);
        let script = shell::Script {
            line,
            image: assignment.image.as_deref(),
            shell: assignment.shell.as_deref(),
            env: &assignment.env,
            memory_mb: assignment.limits.memory_mb,
            container: format!("synapse-{}-{}-{}", std::process::id(), task_id, assignment.attempt_id),
        };
        let work = output.with_file_name("work");

        fs::create_dir_all(&work)?;

        let ran = Arc::new(AtomicBool::new(false));
        let following = self.follow(
            follow::Follow {
                log: log.clone(),
                task_id,
                agent_id: agent_id.clone(),
                attempt_id: assignment.attempt_id,
            },
            ran.clone(),
            lost.clone(),
        );

        let running = self.control.command();
        let result = shell::run(&script, &work, &log, timeout, &lost, &self.control.signal);

        drop(running);

        let elapsed_ms = started.elapsed().as_millis() as u64;

        ran.store(true, Ordering::Relaxed);
        let _ = following.join();

        if lost.load(Ordering::Relaxed) {
            stop.store(true, Ordering::Relaxed);
            let _ = beat.join();

            println!("task {task_id}: the server took it back after {elapsed_ms} ms");

            return Ok(false);
        }

        let mut outcome = result.unwrap_or_else(|error| format!("could not start: {error:#}"));
        let mut completed = outcome == "Completed";

        if log.is_file() {
            let uploaded = fs::read(&log)
                .map_err(Into::into)
                .and_then(|bytes| insist(|| self.client.put_output(task_id, shell::LOG_NAME, bytes.clone())));

            if let Err(error) = uploaded {
                completed = false;
                outcome = format!("upload failed: {error:#}");
            }
        }

        stop.store(true, Ordering::Relaxed);
        let _ = beat.join();

        println!("task {task_id}: {outcome} in {elapsed_ms} ms");

        let completion = Completion {
            agent_id,
            attempt_id: assignment.attempt_id,
            outcome,
            completed,
            fuel_used: 0,
            elapsed_ms,
        };

        insist(|| self.client.complete(task_id, &completion))?;

        Ok(completed)
    }

    fn run_task(&self, assignment: &Assignment, input: &Path, output: &Path) -> Result<bool> {
        if let Some(line) = &assignment.command {
            return self.run_command(assignment, line, output);
        }

        let agent_id = self.agent_id();
        let task_id = assignment.task_id;

        let stop = Arc::new(AtomicBool::new(false));
        let beat = self.heartbeat(task_id, &agent_id, assignment.attempt_id, stop.clone(), Arc::default());

        let prepared = match self.control.signal.hold() {
            true => self.prepare(assignment, input),
            false => Err(anyhow!("the agent is paused")),
        };

        let (outcome, completed, fuel_used, elapsed_ms) = match prepared {
            Ok(module) => {
                let spec = TaskSpec {
                    args: assignment.args.clone(),
                    input_dir: input.to_path_buf(),
                    output_dir: output.to_path_buf(),
                    limits: Limits {
                        memory_bytes: usize::try_from(assignment.limits.memory_mb.saturating_mul(1 << 20)).unwrap_or(usize::MAX),
                        fuel: assignment.limits.fuel,
                        timeout: Duration::from_secs(assignment.limits.timeout_secs),
                    },
                    signal: self.control.signal.clone(),
                };

                let started = Instant::now();
                let result = self.runtime.run(&module, &spec);
                let elapsed = started.elapsed().as_millis() as u64;

                match result {
                    Ok(report) => (
                        format!("{:?}", report.outcome),
                        report.outcome == Outcome::Completed,
                        report.fuel_used,
                        elapsed,
                    ),
                    Err(error) => (format!("runtime error: {error}"), false, 0, elapsed),
                }
            }
            Err(error) => (format!("prepare failed: {error:#}"), false, 0, 0),
        };

        let mut completed = completed;
        let mut outcome = outcome;

        if completed {
            if let Err(error) = self.upload(task_id, output) {
                completed = false;
                outcome = format!("upload failed: {error:#}");
            }
        }

        stop.store(true, Ordering::Relaxed);
        let _ = beat.join();

        println!(
            "task {task_id} attempt {}: {} in {} ms",
            assignment.attempt_id, outcome, elapsed_ms
        );

        let completion = Completion {
            agent_id,
            attempt_id: assignment.attempt_id,
            outcome,
            completed,
            fuel_used,
            elapsed_ms,
        };

        insist(|| self.client.complete(task_id, &completion))?;

        Ok(completed)
    }

    fn prepare(&self, assignment: &Assignment, input: &Path) -> Result<Module> {
        let module = self.module(&assignment.module_sha)?;

        for name in &assignment.input_names {
            if !safe_name(name) {
                bail!("unsafe file name {name:?}");
            }

            let bytes = self.client.get_input(assignment.task_id, name)?;
            fs::write(input.join(name), bytes)?;
        }

        Ok(module)
    }

    fn upload(&self, task_id: u64, output: &Path) -> Result<()> {
        for (name, path) in files::outputs(output)? {
            let bytes = fs::read(&path)?;

            insist(|| self.client.put_output(task_id, &name, bytes.clone()))?;
        }

        Ok(())
    }

    fn heartbeat(
        &self,
        task_id: u64,
        agent_id: &str,
        attempt_id: u64,
        stop: Arc<AtomicBool>,
        lost: Arc<AtomicBool>,
    ) -> thread::JoinHandle<()> {
        let client = self.side_client();
        let agent_id = agent_id.to_string();

        thread::spawn(move || {
            let Ok(client) = client else {
                return;
            };

            let mut waited = Duration::ZERO;

            while !stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(250));
                waited += Duration::from_millis(250);

                if waited >= Duration::from_secs(HEARTBEAT_SECS) {
                    waited = Duration::ZERO;

                    if let Err(error) = client.heartbeat(task_id, &agent_id, attempt_id) {
                        eprintln!("task {task_id}: heartbeat failed: {error:#}");
                        lost.fetch_or(follow::taken_back(&error), Ordering::Relaxed);
                    }
                }
            }
        })
    }

    fn follow(&self, follow: follow::Follow, stop: Arc<AtomicBool>, lost: Arc<AtomicBool>) -> thread::JoinHandle<()> {
        let client = self.side_client();

        thread::spawn(move || {
            if let Ok(client) = client {
                follow.run(&client, stop, lost);
            }
        })
    }

    fn side_client(&self) -> Result<Client> {
        let client = Client::new(&self.client_base(), &self.client_token())?;

        Ok(match self.client.identity() {
            Some(identity) => client.with_identity(identity),
            None => client,
        })
    }

    fn client_base(&self) -> String {
        self.client.base().to_string()
    }

    fn client_token(&self) -> String {
        self.client.token().to_string()
    }
}
