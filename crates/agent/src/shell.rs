use std::fs::File;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;

pub const LOG_NAME: &str = "output.log";

pub fn run(line: &str, dir: &Path, log: &Path, timeout: Duration) -> Result<String> {
    let file = File::create(log)?;

    let mut command = shell(line);

    command
        .current_dir(dir)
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

            return Ok("TimedOut".to_string());
        }

        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(unix)]
fn shell(line: &str) -> Command {
    use std::os::unix::process::CommandExt;

    let mut command = Command::new("sh");
    command.arg("-c").arg(line).process_group(0);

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
fn kill_tree(child: &mut Child) {
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .status();

    let _ = child.wait();
}

#[cfg(windows)]
fn kill_tree(child: &mut Child) {
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .status();

    let _ = child.wait();
}
