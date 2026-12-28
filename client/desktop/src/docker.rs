#[cfg(any(windows, target_os = "linux"))]
use std::process::Command;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use synapse_agent::Docker;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Install,
    Start,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Found {
    Missing,
    Stopped,
    Running,
}

#[derive(Debug, Serialize)]
pub struct Engine {
    /// Whether the app has something to say about Docker on this system.
    supported: bool,
    os: &'static str,
    state: Found,
    action: Option<Action>,
}

fn action(os: &str, state: Found) -> Option<Action> {
    match (os, state) {
        ("windows", Found::Missing) => Some(Action::Install),
        ("windows" | "linux", Found::Stopped) => Some(Action::Start),
        _ => None,
    }
}

fn engine(os: &'static str, state: Found) -> Engine {
    Engine {
        supported: matches!(os, "windows" | "linux"),
        os,
        state,
        action: action(os, state),
    }
}

pub fn look() -> Engine {
    let state = match synapse_agent::docker_state() {
        Docker::Missing => Found::Missing,
        Docker::Stopped => Found::Stopped,
        Docker::Running => Found::Running,
    };

    engine(std::env::consts::OS, state)
}

/// Does what the user confirmed, and only what `look` offers now.
pub fn act(wanted: Action) -> Result<()> {
    if look().action != Some(wanted) {
        bail!("Docker changed in the meantime, look again");
    }

    match wanted {
        Action::Install => install(),
        Action::Start => start(),
    }
}

/// Runs winget in a console of its own, where the user reads and answers what it and the installer ask.
#[cfg(windows)]
fn install() -> Result<()> {
    if !succeeds(hidden("winget").arg("--version")) {
        bail!("winget is not on this machine: download Docker Desktop from https://docs.docker.com/desktop/setup/install/windows-install/");
    }

    hidden("cmd")
        .args(["/c", "start", "Install Docker Desktop", "cmd", "/k"])
        .args(["winget", "install", "--exact", "--id", "Docker.DockerDesktop", "--source", "winget"])
        .spawn()?;

    Ok(())
}

#[cfg(not(windows))]
fn install() -> Result<()> {
    bail!("Synapse installs Docker only on Windows")
}

#[cfg(windows)]
fn start() -> Result<()> {
    let program = synapse_agent::docker_desktop_dir().map(|dir| dir.join("Docker Desktop.exe")).filter(|path| path.is_file());

    let Some(program) = program else {
        bail!("Docker Desktop is not installed: start your Docker engine by hand");
    };

    Command::new(program).spawn()?;

    Ok(())
}

/// Starts the service of the user when there is one, and else the one of the system, for which the system asks for a
/// password.
#[cfg(target_os = "linux")]
fn start() -> Result<()> {
    let own = ["docker-desktop", "docker"].into_iter().find(|unit| succeeds(hidden("systemctl").args(["--user", "cat", unit])));
    let mut command = hidden("systemctl");

    match own {
        Some(unit) => command.args(["--user", "start", unit]),
        None => command.args(["start", "docker"]),
    };

    let done = command.output()?;

    if !done.status.success() {
        bail!("could not start Docker: {}", String::from_utf8_lossy(&done.stderr).trim());
    }

    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn start() -> Result<()> {
    bail!("start Docker by hand on this system")
}

#[cfg(any(windows, target_os = "linux"))]
fn hidden(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        command.creation_flags(CREATE_NO_WINDOW);
    }

    command
}

#[cfg(any(windows, target_os = "linux"))]
fn succeeds(command: &mut Command) -> bool {
    command.output().is_ok_and(|done| done.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_system_offers_only_what_it_can_do() {
        assert_eq!(action("windows", Found::Missing), Some(Action::Install));
        assert_eq!(action("windows", Found::Stopped), Some(Action::Start));
        assert_eq!(action("linux", Found::Stopped), Some(Action::Start));
        assert_eq!(action("linux", Found::Missing), None);
        assert_eq!(action("macos", Found::Missing), None);
        assert_eq!(action("macos", Found::Stopped), None);
        assert_eq!(action("windows", Found::Running), None);
        assert!(!engine("macos", Found::Missing).supported);
        assert!(engine("linux", Found::Missing).supported);
    }
}
