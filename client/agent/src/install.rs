use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use synapse_core::nodes::{installs_any, plan, Rights, Step};
use synapse_protocol::tools::{InstallOrder, InstallReport, InstallState};

use crate::{shell, Agent, LOOK};

const LIMIT: Duration = Duration::from_secs(20 * 60);
const REPORT_EVERY: Duration = Duration::from_secs(5);
const LOG_BYTES: u64 = 4096;
const REFUSED: &str = "this machine does not allow remote installation";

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

/// Whether the agent has the rights to install anything, asked once.
pub(crate) fn able() -> bool {
    static ABLE: OnceLock<bool> = OnceLock::new();

    *ABLE.get_or_init(|| installs_any(std::env::consts::OS, rights()))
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

fn already_installed(program: &str, code: Option<i32>) -> bool {
    let known = [0x8a15_002b_u32 as i32, 0x8a15_0061_u32 as i32];

    program == "winget" && code.is_some_and(|code| known.contains(&code))
}

/// Runs the steps one after the other, and calls `progress` while a program runs.
fn run(steps: &[Step], log: &Path, limit: Duration, stopped: impl Fn() -> bool, progress: impl Fn()) -> Result<(), String> {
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
                Some(status) if status.success() || already_installed(program, status.code()) => break,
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
            tracing::warn!("could not report the installation of {}: {error:#}", order.tool);
        }
    }

    fn install(&self, order: &InstallOrder) {
        tracing::info!("installing {}, as the owner of the cluster asked", order.tool);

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
    #[cfg(windows)]
    use synapse_core::nodes::{dirs, steps, PORTABLE};

    use super::*;

    #[test]
    fn a_package_that_winget_already_has_is_not_a_failure() {
        assert!(already_installed("winget", Some(0x8a15_002b_u32 as i32)));
        assert!(!already_installed("winget", Some(0x8a15_0010_u32 as i32)));
        assert!(!already_installed("apt-get", Some(0x8a15_002b_u32 as i32)));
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

    #[cfg(windows)]
    #[test]
    #[ignore = "downloads every tool from the internet"]
    fn every_build_installs_for_the_user_and_is_detected() {
        let root = crate::files::private_dir(&std::env::temp_dir()).unwrap();
        let log = root.join("install.log");

        for portable in PORTABLE {
            let done = run(&steps(portable, &root), &log, LIMIT, || false, || {});

            assert_eq!(done, Ok(()), "{}: {}", portable.name, std::fs::read_to_string(&log).unwrap_or_default());
        }

        let path = std::env::join_paths(dirs(&root)).unwrap();
        let found = crate::tools::Scanner::default().scan_in(&path);
        let names: Vec<&str> = found.iter().map(|tool| tool.name.as_str()).collect();

        assert_eq!(names, PORTABLE.iter().map(|portable| portable.name).collect::<Vec<_>>());
        assert!(found.iter().all(|tool| !tool.version.is_empty()), "{found:?}");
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
