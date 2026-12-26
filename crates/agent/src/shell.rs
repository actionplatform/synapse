use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};

pub const LOG_NAME: &str = "output.log";

pub struct Script<'a> {
    pub line: &'a str,
    pub image: Option<&'a str>,
    pub env: &'a BTreeMap<String, String>,
    pub container: String,
    pub memory_mb: u64,
}

pub fn run(script: &Script, dir: &Path, log: &Path, timeout: Duration) -> Result<String> {
    if let Some(image) = script.image.filter(|image| image.starts_with('-')) {
        bail!("{image:?} is not an image name");
    }

    let file = File::create(log)?;

    let mut command = match script.image {
        Some(image) => docker(script, image, dir),
        None => shell(script.line),
    };

    isolate(&mut command);

    command
        .current_dir(dir)
        .envs(script.env)
        .env_remove("SYNAPSE_TOKEN")
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file);

    let mut child = command.spawn()?;
    let started = Instant::now();

    loop {
        if let Some(status) = child.try_wait()? {
            let outcome = match status.code() {
                Some(0) => "Completed".to_string(),
                Some(code) => format!("exit code {code}"),
                None => "killed by signal".to_string(),
            };

            return Ok(outcome);
        }

        if started.elapsed() >= timeout {
            kill_tree(&mut child);

            if script.image.is_some() {
                let _ = Command::new("docker")
                    .args(["rm", "-f", &script.container])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }

            return Ok("TimedOut".to_string());
        }

        thread::sleep(Duration::from_millis(100));
    }
}

fn docker(script: &Script, image: &str, dir: &Path) -> Command {
    let mut command = Command::new("docker");

    command
        .args(["run", "--rm", "--name", &script.container, "-w", "/work", "-v"])
        .arg(format!("{}:/work", dir.display()));

    if script.memory_mb > 0 {
        command.arg("--memory").arg(format!("{}m", script.memory_mb));
    }

    for (key, value) in script.env {
        command.arg("-e").arg(format!("{key}={value}"));
    }

    command.args([image, "sh", "-ec", script.line]);

    command
}

#[cfg(unix)]
fn shell(line: &str) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(line);

    command
}

#[cfg(windows)]
fn shell(line: &str) -> Command {
    use std::os::windows::process::CommandExt;

    let mut command = Command::new("cmd");
    command.arg("/C").raw_arg(line);

    command
}

#[cfg(unix)]
fn isolate(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    command.process_group(0);
}

#[cfg(windows)]
fn isolate(_command: &mut Command) {}

#[cfg(unix)]
fn kill_tree(child: &mut Child) {
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .status();

    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(windows)]
fn kill_tree(child: &mut Child) {
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .status();

    let _ = child.kill();
    let _ = child.wait();
}
