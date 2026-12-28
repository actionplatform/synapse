mod battery;
mod cache;
mod control;
mod device;
mod docker;
mod excerpt;
mod files;
mod follow;
mod heartbeat;
mod install;
mod interrupt;
mod labels;
mod leftovers;
mod modules;
mod pause;
mod project;
mod retry;
mod room;
mod server;
mod shell;
mod throttle;
mod tools;
mod usage;

use std::fs::{self, File};
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, ensure, Result};
use synapse_core::artifacts;
use synapse_core::nodes::{declared_memory, labels, slots, Labels};
use synapse_protocol::cluster;
use synapse_protocol::identity::{self, safe_name, Identity};
use synapse_protocol::project::{Project, CACHE_FEATURE, FILES_FEATURE, PATCH_NAME};
use synapse_protocol::{
    spread, Assignment, Attempt, Client, Completion, NodeLabels, RegisterRequest, Rejected, GRACE_SECS, GRPC_FEATURE,
    HEARTBEAT_SECS, LEASE_SECS, PROTOCOL_VERSION,
};
use synapse_runtime::{Limits, Module, Outcome, Runtime, Signal, TaskSpec};
use sysinfo::System;

use cache::Caches;
use excerpt::Excerpt;
use heartbeat::Heartbeat;
use modules::Modules;
use project::Projects;
use retry::Retry;
use room::Room;
use server::{Content, Server};
use tools::Scanner;

pub use control::{Control, Status};
pub use docker::{desktop_dir as docker_desktop_dir, state as docker_state, Docker};
pub use interrupt::stop_on_signal;

const RESEND_PAUSE: Duration = Duration::from_secs(3);
const LOOK: Duration = Duration::from_millis(100);
/// How often a slot of a paused agent wakes, although the end of the pause wakes it too.
const PAUSED: Duration = Duration::from_secs(60);
/// How long a stop waits for the tasks and the server. Docker kills a container that takes 10 seconds to end, and Windows
/// a program that takes 5 after its console closed.
const END_LIMIT: Duration = Duration::from_secs(if cfg!(windows) { 4 } else { 8 });
/// How many folders of ended tasks wait to be deleted before a slot deletes its own.
const MAX_ENDED: usize = 4;
const MIN_OUTPUT_BYTES: u64 = 64 << 20;
/// The largest file to send to a server that accepts more, or that does not tell its limit.
const MAX_UPLOAD_BYTES: u64 = 1 << 30;

pub struct Config {
    pub server: String,
    pub token: String,
    pub name: Option<String>,
    pub concurrency: Option<usize>,
    pub memory_mb: Option<u64>,
    pub wasm_only: bool,
    /// Refuses the commands that do not run in a container.
    pub containers_only: bool,
    pub labels: Vec<String>,
    pub taints: Vec<String>,
    pub key_file: Option<PathBuf>,
    pub work_dir: Option<PathBuf>,
    pub control: Arc<Control>,
}

/// A task that ended, whose folder is still there.
struct Ended {
    task_id: u64,
    dir: PathBuf,
    image: Option<String>,
}

struct Agent {
    server: Server,
    retry: Retry,
    request: RegisterRequest,
    agent_id: Mutex<String>,
    registrations: Mutex<u64>,
    labels: Mutex<Labels>,
    /// Set when the tools may have changed.
    stale: AtomicBool,
    /// The last installation the agent took.
    installed: Mutex<String>,
    runtime: Runtime,
    modules: Modules<Module>,
    projects: Projects,
    room: Room,
    caches: Caches,
    /// Takes the folders of the tasks that ended, and nothing when the agent does.
    ended: SyncSender<Option<Ended>>,
    work_dir: PathBuf,
    /// The largest file that the server accepts.
    max_upload: AtomicU64,
    control: Arc<Control>,
}

/// Repeats a call that did not reach the server, for as long as the server keeps the task for a silent node.
fn insist(mut call: impl FnMut() -> Result<()>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(LEASE_SECS + GRACE_SECS);

    loop {
        let Err(error) = call() else {
            return Ok(());
        };

        let pause = spread(RESEND_PAUSE);

        if error.is::<Rejected>() || Instant::now() + pause >= deadline {
            return Err(error);
        }

        thread::sleep(pause);
    }
}

/// Waits until the threads end. After a stop they get no longer than `END_LIMIT`.
fn finish(signal: &Signal, threads: &[JoinHandle<()>]) {
    let mut stopped = None;

    while threads.iter().any(|thread| !thread.is_finished()) {
        if signal.stopped() && stopped.get_or_insert_with(Instant::now).elapsed() >= END_LIMIT {
            return;
        }

        thread::sleep(LOOK);
    }
}

/// What a module may keep in its output directory: never more than half of the free disk, unless that is very little.
fn output_limit(free: Option<u64>) -> u64 {
    let most = Limits::default().output_bytes;

    free.map_or(most, |free| (free / 2).clamp(MIN_OUTPUT_BYTES, most))
}

/// The size of the machine code of a module.
fn code_bytes(module: &Module) -> u64 {
    let code = module.image_range();

    (code.end as usize).saturating_sub(code.start as usize) as u64
}

fn attempt(assignment: &Assignment, agent_id: &str) -> Attempt {
    Attempt {
        agent_id: agent_id.to_string(),
        id: assignment.attempt_id,
    }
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

/// Works until the control of `config` stops it.
pub fn run(config: Config) -> Result<()> {
    let token = join_token(&config.token)?;

    if !config.wasm_only && !config.containers_only {
        if let Err(error) = shell::posix("true") {
            tracing::warn!("{error:#}");
        }
    }

    let cpus = usage::cores();
    let mut system = System::new();
    system.refresh_memory();

    let remote_install = !config.wasm_only && config.control.remote_install() && install::able();

    let looks = !config.wasm_only && !cfg!(target_os = "android");
    let (found, tools) = mpsc::channel();

    let scanning = looks.then(|| {
        thread::spawn(move || {
            let mut scanner = Scanner::default();
            let _ = found.send(scanner.scan());

            scanner
        })
    });

    let request = RegisterRequest {
        protocol: PROTOCOL_VERSION,
        name: config.name.clone().or_else(System::host_name).unwrap_or_else(|| "agent".into()),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cpus,
        memory_mb: declared_memory(config.memory_mb, system.total_memory() / (1024 * 1024)),
        shell: !config.wasm_only,
        containers_only: config.containers_only,
        labels: labels(&config.labels, !config.wasm_only && docker::answers_soon()),
        taints: config.taints.clone(),
        on_battery: None,
        features: vec![FILES_FEATURE.into(), CACHE_FEATURE.into()],
        device: config.control.device().or_else(device::machine).map(|machine| identity::device(&cluster::id(&token), &machine)),
        tools: tools.recv_timeout(docker::SOON).unwrap_or_default(),
        remote_install,
    };

    let key_file = match &config.key_file {
        Some(path) => path.clone(),
        None => {
            std::env::home_dir().ok_or_else(|| anyhow!("no home directory, pass --key-file"))?.join(".synapse").join("node.key")
        }
    };
    let identity = Identity::load_or_create(&key_file)?;
    let cache_dir = cache::place(&std::path::absolute(&key_file)?.with_file_name("cache"), &cluster::id(&token));

    let folder = files::work_dir(config.work_dir.as_deref(), &key_file)?;
    let work_dir = folder.path().to_path_buf();
    let own = work_dir.clone();

    thread::spawn(move || {
        let mut parents = vec![std::env::temp_dir()];

        parents.extend(own.parent().filter(|parent| *parent != parents[0]).map(Path::to_path_buf));

        for parent in parents {
            files::sweep(&parent, &own);
        }
    });

    tracing::info!("node key {}", &identity.public_key()[..12]);
    tracing::info!("the tasks work in {}", work_dir.display());

    let (ended, folders) = mpsc::sync_channel::<Option<Ended>>(MAX_ENDED);

    let agent = Arc::new(Agent {
        server: Server::new(Client::new(&config.server, &token)?.with_identity(identity))?,
        retry: Retry::default(),
        labels: Mutex::new(Labels::new(NodeLabels {
            labels: request.labels.clone(),
            tools: request.tools.clone(),
            remote_install: request.remote_install,
        })),
        stale: AtomicBool::new(false),
        installed: Mutex::default(),
        request,
        agent_id: Mutex::new(String::new()),
        registrations: Mutex::new(0),
        runtime: Runtime::new().map_err(|e| anyhow!("{e}"))?,
        modules: Modules::new(code_bytes),
        projects: Projects::new(cache::projects(&cache_dir, &work_dir)),
        ended,
        room: Room::default(),
        caches: Caches::new(cache_dir),
        work_dir,
        max_upload: AtomicU64::new(MAX_UPLOAD_BYTES),
        control: config.control.clone(),
    });

    let joiner = agent.clone();

    finish(&agent.control.signal, &[thread::spawn(move || joiner.register())]);

    let leaver = agent.clone();
    let leaving = thread::spawn(move || leaver.leave_at_the_end());

    let slots = slots(config.concurrency, cpus);
    let reporter = agent.clone();

    thread::spawn(move || reporter.report_usage(slots));

    let pauses = agent.clone();

    thread::spawn(move || pauses.report_pause());

    if let Some(scanning) = scanning {
        let watcher = agent.clone();
        let given = config.labels.clone();

        thread::spawn(move || watcher.watch_labels(given, scanning.join().unwrap_or_default()));
    }

    let workers = (0..slots).map(|_| {
        let agent = agent.clone();
        thread::spawn(move || agent.work())
    });
    let cleaner = agent.clone();

    let cleaning = thread::spawn(move || {
        while let Ok(Some(ended)) = folders.recv() {
            cleaner.clean(&ended);
        }
    });
    let threads: Vec<_> = workers.chain([leaving, cleaning]).collect();

    agent.control.signal.until_stop();
    finish(&agent.control.signal, &threads);
    drop(folder);

    if agent.control.status().revoked {
        bail!("{}. To join as a new node, delete {}", control::REVOKED, key_file.display());
    }

    if agent.control.status().replaced {
        bail!(agent.control.status().message);
    }

    Ok(())
}

impl Agent {
    fn agent_id(&self) -> String {
        self.agent_id.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    fn labels(&self) -> MutexGuard<'_, Labels> {
        self.labels.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn register(&self) {
        let mut delay = Duration::from_secs(1);

        while !self.control.signal.stopped() {
            let has = self.labels().register();
            let request = RegisterRequest {
                on_battery: self.control.on_battery(),
                labels: has.labels.clone(),
                tools: has.tools.clone(),
                remote_install: has.remote_install,
                ..self.request.clone()
            };

            match self.server.http().register(&request) {
                Ok(response) => {
                    tracing::info!(
                        "registered as {} ({}, {} cpus, {} MB)",
                        response.agent_id,
                        self.request.name,
                        self.request.cpus,
                        self.request.memory_mb
                    );

                    self.server.speaks_grpc(response.features.iter().any(|feature| feature == GRPC_FEATURE));
                    *self.agent_id.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = response.agent_id;
                    self.labels().told(has);

                    let max_upload = response.max_upload_bytes.unwrap_or(u64::MAX).min(MAX_UPLOAD_BYTES);

                    self.max_upload.store(max_upload, Ordering::Relaxed);

                    self.control.set_limits(response.limits);
                    self.control.set_present(true);
                    self.control.update(|status| {
                        status.joined = true;
                        status.message = String::new();
                    });

                    return;
                }
                Err(error) if self.control.heed(&error) => return,
                Err(error) => {
                    let pause = spread(delay);

                    self.control.fail(format!("register failed: {error:#}; retrying in {:.1}s", pause.as_secs_f64()));
                    self.control.signal.idle(pause);
                    delay = (delay * 2).min(Duration::from_secs(15));
                }
            }
        }
    }

    /// Tells the server that the node leaves, so its tasks do not wait for the lease to expire.
    fn leave_at_the_end(&self) {
        self.control.signal.until_stop();

        let agent_id = self.agent_id();

        if !agent_id.is_empty() && self.control.status().joined {
            let _ = self.server.http().leave(&agent_id);
            self.control.update(|status| status.joined = false);
        }

        self.control.set_present(false);

        let _ = self.ended.send(None);
    }

    fn registration(&self) -> u64 {
        *self.registrations.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn register_again(&self, seen: u64) {
        let mut current = self.registrations.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        if *current == seen {
            self.register();
            *current += 1;
        }
    }

    fn work(&self) {
        while !self.control.signal.stopped() {
            if self.control.signal.paused() {
                self.control.signal.wait(PAUSED);
                continue;
            }

            let Some(place) = self.room.enter() else {
                self.control.signal.idle(Duration::from_secs(1));
                continue;
            };

            let seen = self.registration();
            let agent_id = self.agent_id();

            match self.server.next(&agent_id) {
                Ok(Some(_)) if self.control.signal.stopped() => return,
                Ok(Some(assignment)) => {
                    let task_id = assignment.task_id;

                    place.start(assignment.command.is_some(), assignment.limits.memory_mb);
                    self.retry.passed();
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
                Ok(None) => {
                    self.retry.passed();
                    self.control.update(|status| status.message.clear());
                }
                Err(error) if self.control.heed(&error) => return,
                Err(error) => {
                    drop(place);

                    let unknown = error.downcast_ref::<Rejected>().is_some_and(|rejected| rejected.status.as_u16() == 404);

                    if unknown {
                        self.register_again(seen);
                    } else {
                        self.control.fail(format!("poll failed: {error:#}"));
                        self.control.signal.idle(self.retry.failed());
                    }
                }
            }
        }
    }

    fn module(&self, sha: &str) -> Result<Module> {
        self.modules.get_or_make(sha, || {
            let bytes = self.server.get_module(sha)?;

            self.runtime.compile(&bytes).map_err(|e| anyhow!("{e}"))
        })
    }

    fn execute(&self, assignment: &Assignment) -> Result<bool> {
        let dir = self.work_dir.join(format!("{}-{}", assignment.task_id, assignment.attempt_id));
        let input = dir.join("in");
        let output = dir.join("out");

        fs::create_dir_all(&input)?;
        fs::create_dir_all(&output)?;

        let result = self.run_task(assignment, &input, &output);

        self.discard(Ended {
            task_id: assignment.task_id,
            dir,
            image: assignment.image.clone(),
        });

        result
    }

    /// Deletes the folder of a task beside the slots, or here when too many wait or the agent ends.
    fn discard(&self, ended: Ended) {
        if self.control.signal.stopped() {
            return self.clean(&ended);
        }

        if let Err(TrySendError::Full(Some(ended)) | TrySendError::Disconnected(Some(ended))) = self.ended.try_send(Some(ended)) {
            self.clean(&ended);
        }
    }

    fn clean(&self, ended: &Ended) {
        if let Err(error) = leftovers::remove(&ended.dir, ended.image.as_deref()) {
            self.control.fail(format!("task {}: files stay in {}: {error}", ended.task_id, ended.dir.display()));
        }
    }

    fn run_command(&self, assignment: &Assignment, line: &str, output: &Path) -> Result<bool> {
        if !self.request.shell {
            bail!("shell task refused: this agent runs only WebAssembly");
        }

        let agent_id = self.agent_id();
        let task_id = assignment.task_id;
        let log = output.join(shell::LOG_NAME);

        tracing::info!("task {task_id}: running command: {line}");

        let lost = Arc::new(AtomicBool::new(false));
        let beat = self.heartbeat(assignment, &agent_id, lost.clone());

        let started = Instant::now();
        let timeout = Duration::from_secs(assignment.limits.timeout_secs);
        let image = assignment.image.as_deref();
        let cache = assignment.cache.as_deref().map(|name| self.caches.open(name, image)).transpose();
        let open = cache.as_ref().ok().and_then(Option::as_ref);
        let mut variables = assignment.env.clone();

        if let Some(cache) = open {
            cache.fill(&mut variables);
        }

        let work = output.with_file_name("work");
        let temporary = std::env::temp_dir();
        let scratch = output.with_file_name("tmp");
        let moved = image.is_none() && files::in_memory(&temporary) && !files::in_memory(output);

        if moved && fs::create_dir_all(&scratch).is_ok() {
            variables.entry("TMPDIR".into()).or_insert_with(|| scratch.display().to_string());
        }

        let posix = self.control.shell();
        let script = shell::Script {
            line,
            image,
            shell: assignment.shell.as_deref(),
            posix: &posix,
            env: &variables,
            cache: open.map(cache::Cache::dir),
            max_cpu_millis: assignment.max_cpu_millis,
            memory_mb: assignment.limits.memory_mb,
            container: format!("synapse-{}-{}-{}", std::process::id(), task_id, assignment.attempt_id),
        };

        let (ran, stopped) = mpsc::channel::<()>();
        let following = self.follow(
            follow::Follow {
                log: log.clone(),
                task_id,
                agent_id: agent_id.clone(),
                attempt_id: assignment.attempt_id,
            },
            stopped,
            lost.clone(),
        );

        let running = self.control.command();
        let allowed = match image.is_some() || !self.request.containers_only {
            true => Ok(()),
            false => Err(anyhow!("this machine runs commands only in a container")),
        };
        let opened = allowed.and_then(|()| cache.as_ref().map(drop).map_err(|error| anyhow!("{error:#}")));
        let ready = opened.and_then(|()| Ok(fs::create_dir_all(&work)?));
        let project = ready.and_then(|()| match &assignment.project {
            Some(sha) => self.projects.prepare(&self.server, sha, &work, &lost).map(Some),
            None => Ok(None),
        });
        let result = match &project {
            Ok(_) => shell::run(&script, &work, &log, timeout, &lost, &self.control.signal),
            Err(error) => Err(anyhow!("{error:#}")),
        };

        drop(running);

        let elapsed_ms = started.elapsed().as_millis() as u64;

        drop(ran);
        let _ = following.join();

        if lost.load(Ordering::Relaxed) || self.control.status().revoked {
            tracing::info!("task {task_id}: the server took it back after {elapsed_ms} ms");

            return Ok(false);
        }

        let mut outcome = result.unwrap_or_else(|error| format!("could not start: {error:#}"));
        let mut completed = outcome == "Completed";

        if !completed && self.control.signal.stopped() {
            tracing::info!("task {task_id}: given back, because the agent stopped");

            return Ok(false);
        }

        if !completed {
            if let Some(folder) = files::full(&[&work, &temporary]) {
                outcome = format!("{outcome}; no space is left in {}", folder.display());
            }
        }

        if log.is_file() {
            let attempt = attempt(assignment, &agent_id);
            let limit = excerpt::MAX_LOG.min(self.max_upload.load(Ordering::Relaxed));

            let uploaded = Excerpt::of(&log, limit)
                .map_err(Into::into)
                .and_then(|excerpt| self.send(task_id, &attempt, shell::LOG_NAME, || excerpt.open()));

            if let Err(error) = uploaded {
                completed = false;
                outcome = format!("upload failed: {error:#}");
            }
        }

        if let Ok(project) = &project {
            if let Err(error) = self.return_files(assignment, &agent_id, project.as_ref(), &work) {
                completed = false;
                outcome = format!("{outcome}; not every file came back: {error:#}");
            }
        }

        drop(beat);
        drop(cache);

        if !completed && image.is_some() {
            self.control.signal.call();
        }

        tracing::info!("task {task_id}: {outcome} in {elapsed_ms} ms");

        let completion = Completion {
            agent_id,
            attempt_id: assignment.attempt_id,
            outcome,
            completed,
            fuel_used: 0,
            elapsed_ms,
        };

        insist(|| self.server.http().complete(task_id, &completion))?;

        Ok(completed)
    }

    /// Sends one output, unless the server would refuse its size. `open` gives its size and its bytes for each try.
    fn send(&self, task_id: u64, attempt: &Attempt, name: &str, open: impl Fn() -> io::Result<Content>) -> Result<()> {
        let limit = self.max_upload.load(Ordering::Relaxed);
        let (size, _) = open()?;

        ensure!(size <= limit, "its {size} bytes are more than the {limit} that the server accepts in one file");

        insist(|| self.server.put_output(task_id, attempt, name, &open))
    }

    fn send_file(&self, task_id: u64, attempt: &Attempt, name: &str, path: &Path) -> Result<()> {
        self.send(task_id, attempt, name, || {
            let file = File::open(path)?;

            Ok((file.metadata()?.len(), Box::new(file)))
        })
    }

    /// Sends the files that the task asked for. One that fails does not keep the others back.
    fn return_files(&self, assignment: &Assignment, agent_id: &str, project: Option<&Project>, work: &Path) -> Result<()> {
        let attempt = attempt(assignment, agent_id);
        let patterns = artifacts::patterns(&assignment.artifacts)?;
        let mut result = Ok(());

        for (name, path) in artifacts::matching(work, &patterns)? {
            if [shell::LOG_NAME, PATCH_NAME].contains(&name.as_str()) {
                continue;
            }

            if let Err(error) = self.send_file(assignment.task_id, &attempt, &name, &path) {
                result = Err(error.context(name));
            }
        }

        if let Some(project) = project.filter(|_| assignment.patch) {
            let sha = assignment.project.as_deref().unwrap_or_default();
            let patch = artifacts::patch(work, project, &patterns, |file| self.projects.read(&self.server, sha, file))?;

            if let Some(patch) = patch {
                let patch: Arc<[u8]> = patch.into_bytes().into();
                let size = patch.len() as u64;

                self.send(assignment.task_id, &attempt, PATCH_NAME, || Ok((size, Box::new(Cursor::new(patch.clone())))))?;
            }
        }

        result
    }

    fn run_task(&self, assignment: &Assignment, input: &Path, output: &Path) -> Result<bool> {
        if let Some(line) = &assignment.command {
            return self.run_command(assignment, line, output);
        }

        let agent_id = self.agent_id();
        let task_id = assignment.task_id;

        let lost = Arc::new(AtomicBool::new(false));
        let beat = self.heartbeat(assignment, &agent_id, lost.clone());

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
                        output_bytes: output_limit(usage::disk(output).map(|(free, _)| free)),
                    },
                    signal: self.control.signal.clone(),
                    lost: lost.clone(),
                };

                let started = Instant::now();
                let result = self.runtime.run(&module, &spec);
                let elapsed = started.elapsed().as_millis() as u64;

                match result {
                    Ok(report) => {
                        (format!("{:?}", report.outcome), report.outcome == Outcome::Completed, report.fuel_used, elapsed)
                    }
                    Err(error) => (format!("runtime error: {error}"), false, 0, elapsed),
                }
            }
            Err(error) => (format!("prepare failed: {error:#}"), false, 0, 0),
        };

        if lost.load(Ordering::Relaxed) || self.control.status().revoked {
            tracing::info!("task {task_id}: the server took it back after {elapsed_ms} ms");

            return Ok(false);
        }

        if !completed && self.control.signal.stopped() {
            tracing::info!("task {task_id}: given back, because the agent stopped");

            return Ok(false);
        }

        let mut completed = completed;
        let mut outcome = outcome;

        if completed {
            if let Err(error) = self.upload(task_id, &attempt(assignment, &agent_id), output) {
                completed = false;
                outcome = format!("upload failed: {error:#}");
            }
        }

        drop(beat);

        tracing::info!("task {task_id} attempt {}: {} in {} ms", assignment.attempt_id, outcome, elapsed_ms);

        let completion = Completion {
            agent_id,
            attempt_id: assignment.attempt_id,
            outcome,
            completed,
            fuel_used,
            elapsed_ms,
        };

        insist(|| self.server.http().complete(task_id, &completion))?;

        Ok(completed)
    }

    fn prepare(&self, assignment: &Assignment, input: &Path) -> Result<Module> {
        let module = self.module(&assignment.module_sha)?;

        for name in &assignment.input_names {
            if !safe_name(name) {
                bail!("unsafe file name {name:?}");
            }

            let bytes = self.server.get_input(assignment.task_id, name)?;
            fs::write(input.join(name), bytes)?;
        }

        Ok(module)
    }

    fn upload(&self, task_id: u64, attempt: &Attempt, output: &Path) -> Result<()> {
        for (name, path) in files::outputs(output)? {
            self.send_file(task_id, attempt, &name, &path)?;
        }

        Ok(())
    }

    fn heartbeat(&self, assignment: &Assignment, agent_id: &str, lost: Arc<AtomicBool>) -> Heartbeat {
        let server = self.server.beside();
        let agent_id = agent_id.to_string();
        let (task_id, attempt_id) = (assignment.task_id, assignment.attempt_id);
        let watch = server.watch(task_id, attempt_id, &lost);
        let interval = Duration::from_secs(HEARTBEAT_SECS);
        let control = self.control.clone();

        Heartbeat::start(task_id, interval, lost, move || {
            let _watching = &watch;

            server.heartbeat(task_id, &agent_id, attempt_id, interval).inspect_err(|error| {
                control.heed(error);
            })
        })
    }

    fn follow(&self, follow: follow::Follow, stop: mpsc::Receiver<()>, lost: Arc<AtomicBool>) -> JoinHandle<()> {
        let server = self.server.beside();

        thread::spawn(move || follow.run(&server, stop, lost))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_of_a_module_leaves_half_of_the_free_disk() {
        assert_eq!(output_limit(None), 4 << 30);
        assert_eq!(output_limit(Some(100 << 30)), 4 << 30);
        assert_eq!(output_limit(Some(2 << 30)), 1 << 30);
        assert_eq!(output_limit(Some(0)), MIN_OUTPUT_BYTES);
    }
}
