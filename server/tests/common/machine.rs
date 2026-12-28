use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use synapse_agent::{Config, Control};
use synapse_protocol::{cluster, Client, JobInfo, LimitsSpec, NewTask};

use super::KEYS;

/// A real agent of this process, stopped when dropped.
pub struct Machine {
    pub dir: PathBuf,
    control: Arc<Control>,
    running: Option<JoinHandle<anyhow::Result<()>>>,
}

impl Machine {
    pub fn start(base: &str, owner: &Client) -> Self {
        let number = KEYS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("synapse-machine-{}-{number}", std::process::id()));
        let control = Arc::new(Control::default());

        let config = Config {
            server: base.into(),
            token: cluster::join_token(owner.token()),
            name: Some(format!("machine-{number}")),
            concurrency: Some(2),
            memory_mb: Some(512),
            wasm_only: false,
            containers_only: false,
            labels: Vec::new(),
            taints: Vec::new(),
            key_file: Some(dir.join("node.key")),
            work_dir: Some(dir.clone()),
            control: control.clone(),
        };

        let running = thread::spawn(move || synapse_agent::run(config));

        Self {
            dir,
            control,
            running: Some(running),
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.control.stop();

        if let Some(running) = self.running.take() {
            let _ = running.join();
        }

        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn shell(job: &str, line: &str) -> NewTask {
    NewTask {
        job_id: job.into(),
        command: Some(line.into()),
        limits: LimitsSpec {
            memory_mb: 0,
            fuel: 0,
            timeout_secs: 120,
        },
        ..NewTask::default()
    }
}

pub fn send(owner: &Client, task: &NewTask) -> u64 {
    let id = owner.create_task(task).unwrap().task_id;

    owner.ready(id).unwrap();

    id
}

/// Waits until the job is as `ready` wants it.
pub fn wait(owner: &Client, job: &str, ready: impl Fn(&JobInfo) -> bool) -> JobInfo {
    let deadline = Instant::now() + Duration::from_secs(60);

    loop {
        let info = owner.job(job).unwrap();

        if ready(&info) {
            return info;
        }

        assert!(Instant::now() < deadline, "{info:?}");
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn ended(info: &JobInfo) -> bool {
    info.total > 0 && info.done + info.failed == info.total
}
