use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::shell;

const ANSWER_LIMIT: Duration = Duration::from_secs(20);
/// How long the registration waits for the engine, and for the tools. What takes longer is told after it.
pub(crate) const SOON: Duration = Duration::from_secs(2);
const STEP: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Docker {
    /// No `docker` program on this machine.
    Missing,
    /// The program is there, and it reaches no engine.
    Stopped,
    Running,
}

pub fn state() -> Docker {
    state_within(ANSWER_LIMIT)
}

pub(crate) fn answers_soon() -> bool {
    state_within(SOON) == Docker::Running
}

fn state_within(limit: Duration) -> Docker {
    adopt_path();

    let mut command = Command::new("docker");
    shell::hide(&mut command);
    command.arg("version");

    probe(command, limit)
}

fn probe(mut command: Command, limit: Duration) -> Docker {
    match succeeds(&mut command, limit) {
        None => Docker::Missing,
        Some(true) => Docker::Running,
        Some(false) => Docker::Stopped,
    }
}

/// Whether a program ended well within `limit`, after which it is killed. Nothing when it could not start.
pub(crate) fn succeeds(command: &mut Command, limit: Duration) -> Option<bool> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;

    let deadline = Instant::now() + limit;

    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) => thread::sleep(STEP),
            Err(_) => return Some(false),
        }
    }

    let _ = child.kill();
    let _ = child.wait();

    Some(false)
}

/// The search path with `dir` added at its end, when `dir` holds `program` and is not in the path yet.
#[cfg(any(windows, test))]
fn with_dir(path: &std::ffi::OsStr, dir: &Path, program: &str) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(path).collect();

    if !dir.join(program).is_file() || dirs.iter().any(|known| known == dir) {
        return None;
    }

    dirs.push(dir.to_path_buf());

    std::env::join_paths(dirs).ok()
}

/// The folder of Docker Desktop on Windows, whether it is installed or not.
pub fn desktop_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramFiles").map(|programs| Path::new(&programs).join("Docker").join("Docker"))
}

/// Docker Desktop adds its folder to the path of new processes only, so an agent that already runs has to add it.
#[cfg(windows)]
fn adopt_path() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = desktop_dir().and_then(|dir| with_dir(&path, &dir.join("resources").join("bin"), "docker.exe"));

    if let Some(path) = found {
        std::env::set_var("PATH", path);
    }
}

#[cfg(not(windows))]
fn adopt_path() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_is_not_there_is_missing() {
        assert_eq!(probe(Command::new("synapse-no-such-program"), ANSWER_LIMIT), Docker::Missing);
    }

    #[cfg(unix)]
    #[test]
    fn the_answer_of_the_program_tells_whether_the_engine_runs() {
        let script = |line: &str| {
            let mut command = Command::new("sh");
            command.args(["-c", line]);

            command
        };

        assert_eq!(probe(script("exit 0"), ANSWER_LIMIT), Docker::Running);
        assert_eq!(probe(script("exit 1"), ANSWER_LIMIT), Docker::Stopped);
        assert_eq!(probe(script("sleep 30"), Duration::from_millis(200)), Docker::Stopped);
    }

    #[test]
    fn a_folder_joins_the_path_once_and_only_with_the_program_in_it() {
        let dir = std::env::temp_dir().join(format!("synapse-docker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let path = std::env::join_paths(["first"]).unwrap();

        assert_eq!(with_dir(&path, &dir, "docker.exe"), None);

        std::fs::write(dir.join("docker.exe"), b"").unwrap();

        let added = with_dir(&path, &dir, "docker.exe").unwrap();

        assert_eq!(std::env::split_paths(&added).collect::<Vec<_>>(), [PathBuf::from("first"), dir.clone()]);
        assert_eq!(with_dir(&added, &dir, "docker.exe"), None);

        std::fs::remove_dir_all(dir).unwrap();
    }
}
