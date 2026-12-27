use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use synapse_protocol::tools::{entry_of, InstallOrder, InstallReport, InstallState};

use crate::{portable, shell, Agent, LOOK};

pub(crate) const LIMIT: Duration = Duration::from_secs(20 * 60);
const REPORT_EVERY: Duration = Duration::from_secs(5);
const LOG_BYTES: u64 = 4096;
const REFUSED: &str = "this machine does not allow remote installation";

/// What the agent may do on this machine to install.
#[derive(Clone, Copy, Debug, Default)]
struct Rights {
    /// Runs as root, or as an elevated administrator.
    admin: bool,
    /// May become root without a password.
    sudo: bool,
}

#[derive(Debug)]
pub(crate) enum Step {
    Run(Vec<String>),
    /// The download has to have this SHA-256.
    Verify(PathBuf, &'static str),
    /// Leaves an empty folder.
    Empty(PathBuf),
    /// Moves the first folder to the place of the second.
    Replace(PathBuf, PathBuf),
    Delete(PathBuf),
}

/// The steps that install a tool of the catalog, or why this machine cannot.
fn plan(os: &str, tool: &str, rights: Rights) -> Result<Vec<Step>, String> {
    let entry = entry_of(tool).ok_or_else(|| format!("{tool:?} is not in the catalog of tools"))?;
    let command = |parts: &[&str]| parts.iter().map(|part| part.to_string()).collect::<Vec<_>>();
    let none = || format!("Synapse cannot install {tool} on {os}");

    match os {
        "windows" => {
            let package = entry.winget.ok_or_else(none)?;

            if !package.per_user && !rights.admin {
                let build = portable::of(tool).filter(|_| cfg!(not(target_arch = "x86")));
                let root = portable::root();

                return match (build, root) {
                    (Some(build), Some(root)) => Ok(portable::steps(build, &root)),
                    _ => Err(format!("installing {tool} needs an agent that runs as administrator")),
                };
            }

            let mut install = command(&[
                "winget",
                "install",
                "--exact",
                "--id",
                package.id,
                "--source",
                "winget",
                "--silent",
                "--disable-interactivity",
                "--accept-package-agreements",
                "--accept-source-agreements",
            ]);

            if package.per_user {
                install.extend(command(&["--scope", "user"]));
            }

            Ok(vec![Step::Run(install)])
        }
        "linux" => {
            let package = entry.apt.ok_or_else(none)?;
            let root: &[&str] = match (rights.admin, rights.sudo) {
                (true, _) => &[],
                (false, true) => &["sudo", "-n"],
                _ => {
                    return Err(format!("installing {tool} needs root: run the agent as root, or allow sudo without a password"))
                }
            };
            let apt = |parts: &[&str]| {
                let mut all = command(root);
                all.extend(command(&["env", "DEBIAN_FRONTEND=noninteractive", "apt-get", "-o", "DPkg::Lock::Timeout=60", "-y"]));
                all.extend(command(parts));

                all
            };

            Ok(vec![Step::Run(apt(&["update"])), Step::Run(apt(&["install", package]))])
        }
        _ => Err(none()),
    }
}

fn succeeds(program: &str, args: &[&str]) -> bool {
    let mut command = Command::new(program);
    shell::hide(&mut command);

    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn rights() -> Rights {
    if cfg!(windows) {
        return Rights {
            admin: succeeds("net", &["session"]),
            sudo: false,
        };
    }

    let root = Command::new("id").arg("-u").output().is_ok_and(|shown| String::from_utf8_lossy(&shown.stdout).trim() == "0");

    Rights {
        admin: root,
        sudo: !root && succeeds("sudo", &["-n", "true"]),
    }
}

fn tail(log: &Path) -> String {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = File::open(log)?;
        let size = file.metadata()?.len();
        let mut bytes = Vec::new();

        file.seek(SeekFrom::Start(size.saturating_sub(LOG_BYTES)))?;
        file.read_to_end(&mut bytes)?;

        Ok(bytes)
    };

    String::from_utf8_lossy(&read().unwrap_or_default()).into_owned()
}

fn verify(file: &Path, sha256: &str) -> Result<(), String> {
    let mut hash = Sha256::new();
    let mut open = File::open(file).map_err(|error| format!("could not read the download: {error}"))?;

    std::io::copy(&mut open, &mut hash).map_err(|error| format!("could not read the download: {error}"))?;

    if hex::encode(hash.finalize()) != sha256 {
        return Err("the download does not have the expected checksum".into());
    }

    Ok(())
}

fn delete(dir: &Path) -> Result<(), String> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("could not delete {}: {error}", dir.display())),
        _ => Ok(()),
    }
}

/// Runs the steps one after the other, and calls `progress` while a program runs.
pub(crate) fn run(
    steps: &[Step],
    log: &Path,
    limit: Duration,
    stopped: impl Fn() -> bool,
    progress: impl Fn(),
) -> Result<(), String> {
    let output = File::create(log).map_err(|error| format!("could not write the log: {error}"))?;
    let deadline = Instant::now() + limit;
    let mut reported = Instant::now();

    for step in steps {
        let parts = match step {
            Step::Run(parts) => parts,
            Step::Verify(file, sha256) => {
                verify(file, sha256)?;
                continue;
            }
            Step::Empty(dir) => {
                delete(dir)?;
                fs::create_dir_all(dir).map_err(|error| format!("could not create {}: {error}", dir.display()))?;
                continue;
            }
            Step::Replace(from, to) => {
                delete(to)?;
                fs::rename(from, to).map_err(|error| format!("could not create {}: {error}", to.display()))?;
                continue;
            }
            Step::Delete(dir) => {
                delete(dir)?;
                continue;
            }
        };

        let Some((program, args)) = parts.split_first() else {
            continue;
        };
        let mut command = Command::new(program);
        shell::hide(&mut command);

        let copy = || output.try_clone().map_err(|error| format!("could not write the log: {error}"));

        command.args(args).env_remove("SYNAPSE_TOKEN").stdin(Stdio::null()).stdout(copy()?).stderr(copy()?);

        let mut child = command.spawn().map_err(|error| format!("could not start {program}: {error}"))?;

        loop {
            match child.try_wait().map_err(|error| error.to_string())? {
                Some(status) if status.success() => break,
                Some(status) => return Err(format!("{program} ended with {status}")),
                None => {}
            }

            if stopped() || Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();

                return Err(if stopped() { "the agent stopped" } else { "the installation took too long" }.into());
            }

            if reported.elapsed() >= REPORT_EVERY {
                reported = Instant::now();
                progress();
            }

            thread::sleep(LOOK);
        }
    }

    Ok(())
}

impl Agent {
    /// Installs what the owner of the cluster asked for, once for each order. Never part of a task.
    pub(crate) fn take_order(self: &Arc<Self>, order: InstallOrder) {
        {
            let mut taken = self.installed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

            if *taken == order.id {
                return;
            }

            taken.clone_from(&order.id);
        }

        let agent = self.clone();

        thread::spawn(move || agent.install(&order));
    }

    fn tell(&self, order: &InstallOrder, state: InstallState, log: String) {
        let report = InstallReport {
            id: order.id.clone(),
            state,
            log,
        };

        if let Err(error) = self.server.http().report_install(&self.agent_id(), &report) {
            eprintln!("could not report the installation of {}: {error:#}", order.tool);
        }
    }

    fn install(&self, order: &InstallOrder) {
        println!("installing {}, as the owner of the cluster asked", order.tool);

        if !self.control.remote_install() {
            return self.tell(order, InstallState::Failed, REFUSED.into());
        }

        let steps = match plan(std::env::consts::OS, &order.tool, rights()) {
            Ok(steps) => steps,
            Err(reason) => return self.tell(order, InstallState::Failed, reason),
        };

        self.tell(order, InstallState::Running, String::new());

        let log = self.work_dir.join("install.log");
        let done =
            run(&steps, &log, LIMIT, || self.control.signal.stopped(), || self.tell(order, InstallState::Running, tail(&log)));
        let output = tail(&log);

        let _ = fs::remove_file(&log);

        self.rescan();

        match done {
            Ok(()) => self.tell(order, InstallState::Succeeded, output),
            Err(reason) => self.tell(order, InstallState::Failed, format!("{output}\n{reason}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOBODY: Rights = Rights {
        admin: false,
        sudo: false,
    };
    const ADMIN: Rights = Rights {
        admin: true,
        sudo: false,
    };

    fn command(step: &Step) -> &[String] {
        match step {
            Step::Run(parts) => parts,
            other => panic!("{other:?} runs nothing"),
        }
    }

    #[test]
    fn only_a_tool_of_the_catalog_is_installed() {
        assert!(plan("linux", "go; rm -rf /", ADMIN).unwrap_err().contains("catalog"));
        assert!(plan("macos", "go", ADMIN).unwrap_err().contains("cannot install"));
    }

    #[test]
    fn missing_rights_fail_before_anything_runs() {
        assert!(plan("linux", "go", NOBODY).unwrap_err().contains("needs root"));
        assert!(command(&plan("windows", "python", NOBODY).unwrap()[0]).ends_with(&["--scope".to_string(), "user".to_string()]));
    }

    #[cfg(not(target_arch = "x86"))]
    #[test]
    fn windows_without_administrator_installs_a_checked_build_for_the_user() {
        let user = plan("windows", "go", NOBODY).unwrap();
        let admin = plan("windows", "go", ADMIN).unwrap();

        assert!(user.iter().any(|step| matches!(step, Step::Verify(..))));
        assert!(!user.iter().any(|step| matches!(step, Step::Run(parts) if parts[0] == "winget")));
        assert_eq!(command(&admin[0])[0], "winget");
    }

    #[test]
    fn a_download_with_another_checksum_is_refused() {
        let dir = crate::files::private_dir(&std::env::temp_dir()).unwrap();
        let file = dir.join("download");

        fs::write(&file, "abc").unwrap();

        assert_eq!(verify(&file, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"), Ok(()));
        assert!(verify(&file, &"0".repeat(64)).is_err());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn linux_uses_apt_as_root_or_through_sudo() {
        let root = plan("linux", "go", ADMIN).unwrap();
        let sudo = plan(
            "linux",
            "go",
            Rights {
                admin: false,
                sudo: true,
            },
        )
        .unwrap();

        assert_eq!(command(&root[1]).first().unwrap(), "env");
        assert_eq!(command(&root[1]).last().unwrap(), "golang-go");
        assert_eq!(command(&sudo[0])[..2], ["sudo", "-n"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_log_and_the_failure_of_a_command_are_kept() {
        let log = std::env::temp_dir().join(format!("synapse-install-{}.log", std::process::id()));
        let shell = |line: &str| Step::Run(vec!["sh".to_string(), "-c".to_string(), line.to_string()]);
        let go = |line: &str, limit| run(&[shell(line)], &log, limit, || false, || {});

        assert_eq!(go("echo done", LIMIT), Ok(()));
        assert_eq!(tail(&log), "done\n");
        assert!(go("echo broken >&2; exit 3", LIMIT).unwrap_err().contains("ended with"));
        assert_eq!(tail(&log), "broken\n");
        assert!(go("sleep 30", Duration::from_millis(200)).unwrap_err().contains("too long"));

        fs::remove_file(log).unwrap();
    }
}
