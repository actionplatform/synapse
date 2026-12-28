use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use synapse_protocol::tools::Tool;

use crate::shell;

const ANSWER_LIMIT: Duration = Duration::from_secs(15);
const STEP: Duration = Duration::from_millis(20);
/// A shim, such as the one of rustup, changes its version without changing its file.
const ASK_AGAIN: Duration = Duration::from_secs(3600);
/// How soon a program that did not answer in time is asked again. The wait doubles each time.
const RETRY: Duration = Duration::from_secs(60);

/// The name of a tool, the programs that provide it and what makes them say their version.
const PROBES: &[(&str, &[&str], &str)] = &[
    ("cargo", &["cargo"], "--version"),
    ("cmake", &["cmake"], "--version"),
    ("dotnet", &["dotnet"], "--version"),
    ("gcc", &["gcc"], "--version"),
    ("git", &["git"], "--version"),
    ("go", &["go"], "version"),
    ("java", &["java"], "-version"),
    ("make", &["make"], "--version"),
    ("maven", &["mvn"], "--version"),
    ("node", &["node"], "--version"),
    ("php", &["php"], "--version"),
    ("python", &["python3", "python"], "--version"),
    ("ruby", &["ruby"], "--version"),
];

enum Answer {
    Version(String),
    Failed,
    Late,
}

struct Known {
    changed: Option<SystemTime>,
    asked: Instant,
    version: Option<String>,
    /// How many times in a row the program did not answer in time.
    late: u32,
}

impl Known {
    /// Keeps the version of `before` when the same program does not answer within `limit`.
    fn ask(program: &Path, flag: &str, limit: Duration, before: Option<&Self>) -> Self {
        let changed = changed(program);
        let asked = Instant::now();
        let before = before.filter(|known| known.changed == changed);
        let answer = if usable(program) { answer(program, flag, limit) } else { Answer::Failed };

        let (version, late) = match answer {
            Answer::Version(version) => (Some(version), 0),
            Answer::Failed => (None, 0),
            Answer::Late => (before.and_then(|known| known.version.clone()), before.map_or(0, |known| known.late) + 1),
        };

        Self {
            changed,
            asked,
            version,
            late,
        }
    }

    fn pause(&self) -> Duration {
        match self.late {
            0 => ASK_AGAIN,
            times => RETRY.saturating_mul(2u32.saturating_pow(times - 1)).min(ASK_AGAIN),
        }
    }
}

fn changed(program: &Path) -> Option<SystemTime> {
    program.metadata().and_then(|file| file.modified()).ok()
}

/// Looks for the tools, and asks a program for its version only when it is new or its file changed.
#[derive(Default)]
pub(crate) struct Scanner {
    known: HashMap<PathBuf, Known>,
}

impl Scanner {
    pub(crate) fn forget(&mut self) {
        self.known.clear();
    }

    pub(crate) fn scan(&mut self) -> Vec<Tool> {
        adopt_path();

        let path = std::env::var_os("PATH").unwrap_or_default();

        self.scan_in(&path)
    }

    pub(crate) fn scan_in(&mut self, path: &OsStr) -> Vec<Tool> {
        self.ask_together(path);

        PROBES
            .iter()
            .filter_map(|(name, programs, flag)| {
                let version = programs.iter().flat_map(|program| find(path, program)).find_map(|found| self.ask(found, flag))?;

                Some(Tool {
                    name: name.to_string(),
                    version,
                })
            })
            .collect()
    }

    /// Asks the first program of every tool at the same time, so that a slow one does not hold the others.
    fn ask_together(&mut self, path: &OsStr) {
        let unknown: Vec<(PathBuf, &str)> = PROBES
            .iter()
            .filter_map(|(_, programs, flag)| Some((programs.iter().find_map(|program| find(path, program).next())?, *flag)))
            .filter(|(program, _)| self.fresh(program).is_none())
            .collect();

        let known = &self.known;

        let answers: Vec<Option<Known>> = thread::scope(|scope| {
            let asked: Vec<_> = unknown
                .iter()
                .map(|(program, flag)| scope.spawn(move || Known::ask(program, flag, ANSWER_LIMIT, known.get(program))))
                .collect();

            asked.into_iter().map(|answer| answer.join().ok()).collect()
        });

        for ((program, _), answer) in unknown.into_iter().zip(answers) {
            if let Some(known) = answer {
                self.known.insert(program, known);
            }
        }
    }

    fn fresh(&self, program: &Path) -> Option<&Known> {
        self.known.get(program).filter(|known| known.changed == changed(program) && known.asked.elapsed() < known.pause())
    }

    fn ask(&mut self, program: PathBuf, flag: &str) -> Option<String> {
        if let Some(known) = self.fresh(&program) {
            return known.version.clone();
        }

        let known = Known::ask(&program, flag, ANSWER_LIMIT, self.known.get(&program));
        let version = known.version.clone();

        self.known.insert(program, known);

        version
    }
}

/// Every file of the path that has this name, because the first one may not run.
fn find<'a>(path: &'a OsStr, program: &'a str) -> impl Iterator<Item = PathBuf> + 'a {
    let names: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };

    std::env::split_paths(path)
        .flat_map(move |dir| names.iter().map(move |end| dir.join(format!("{program}{end}"))))
        .filter(|file| file.is_file())
}

/// macOS has programs in `/usr/bin` that only open a window which offers to install the developer tools.
fn usable(program: &Path) -> bool {
    if !cfg!(target_os = "macos") || !program.starts_with("/usr/bin") {
        return true;
    }

    let mut command = Command::new("/usr/bin/xcode-select");

    command.arg("-p").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}

fn answer(program: &Path, flag: &str, limit: Duration) -> Answer {
    let mut command = Command::new(program);
    shell::hide(&mut command);
    command.arg(flag).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());

    let Ok(mut child) = command.spawn() else {
        return Answer::Failed;
    };

    let deadline = Instant::now() + limit;

    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if Instant::now() < deadline => thread::sleep(STEP),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();

                return Answer::Late;
            }
            _ => return Answer::Failed,
        }
    }

    said(child).map_or(Answer::Failed, |text| Answer::Version(version(&text)))
}

fn said(child: Child) -> Option<String> {
    let mut text = String::new();

    child.stdout?.read_to_string(&mut text).ok()?;
    child.stderr?.read_to_string(&mut text).ok()?;

    Some(text)
}

/// The first word of the answer that reads as a version, or nothing.
fn version(text: &str) -> String {
    text.split_whitespace()
        .map(|word| word.trim_start_matches(|c: char| !c.is_ascii_digit()))
        .map(|word| word.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '_').collect::<String>())
        .find(|word| word.contains('.'))
        .unwrap_or_default()
}

/// The folders of `more` that the path does not have yet, added at its end.
#[cfg(any(windows, test))]
fn joined(path: &OsStr, more: &str, variable: impl Fn(&str) -> Option<String>) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    let before = dirs.len();

    for part in more.split(';').map(str::trim).filter(|part| !part.is_empty()) {
        let dir = PathBuf::from(expand(part, &variable));

        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }

    (dirs.len() > before).then(|| std::env::join_paths(dirs).ok()).flatten()
}

/// Replaces `%NAME%` as Windows does.
#[cfg(any(windows, test))]
fn expand(text: &str, variable: &impl Fn(&str) -> Option<String>) -> String {
    let mut parts = text.split('%');
    let mut out = parts.next().unwrap_or_default().to_string();

    while let Some(name) = parts.next() {
        match (variable(name), parts.next()) {
            (Some(value), Some(rest)) => {
                out.push_str(&value);
                out.push_str(rest);
            }
            (_, rest) => {
                out.push('%');
                out.push_str(name);

                if let Some(rest) = rest {
                    out.push('%');
                    out.push_str(rest);
                }
            }
        }
    }

    out
}

/// An installer changes the path of new processes only, so an agent that already runs reads it again.
#[cfg(windows)]
fn adopt_path() {
    let keys = [r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment", r"HKCU\Environment"];

    for key in keys {
        let mut command = Command::new("reg");
        shell::hide(&mut command);

        let Ok(shown) = command.args(["query", key, "/v", "Path"]).output() else {
            continue;
        };

        let text = String::from_utf8_lossy(&shown.stdout);
        let value = text.lines().find_map(|line| line.split_once("_SZ").map(|(_, value)| value.trim()));
        let path = std::env::var_os("PATH").unwrap_or_default();

        if let Some(path) = value.and_then(|value| joined(&path, value, |name| std::env::var(name).ok())) {
            std::env::set_var("PATH", path);
        }
    }

    adopt_installed();
}

/// The tools installed for the user are in no path of the system, and the aliases of the Microsoft Store, which only offer
/// to install, shadow them.
#[cfg(windows)]
fn adopt_installed() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut installed = synapse_core::nodes::root().map(|root| synapse_core::nodes::dirs(&root)).unwrap_or_default();

    if let Some(data) = std::env::var_os("LOCALAPPDATA") {
        installed.extend(python_dirs(Path::new(&data)));
    }

    let dirs = arranged(std::env::split_paths(&path).collect(), installed);

    if let Some(arranged) = std::env::join_paths(dirs).ok().filter(|arranged| *arranged != path) {
        std::env::set_var("PATH", arranged);
    }
}

/// Where the Python installer puts an installation of one user. It changes no path unless asked to.
#[cfg(any(windows, test))]
fn python_dirs(data: &Path) -> Vec<PathBuf> {
    let python = data.join("Programs").join("Python").join("Python312");

    if !python.join("python.exe").is_file() {
        return Vec::new();
    }

    vec![python.join("Scripts"), python]
}

/// The path with the new folders in it, and the aliases of the Microsoft Store at its end.
#[cfg(any(windows, test))]
fn arranged(mut dirs: Vec<PathBuf>, installed: Vec<PathBuf>) -> Vec<PathBuf> {
    for dir in installed {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }

    dirs.sort_by_key(|dir| dir.ends_with(Path::new("Microsoft").join("WindowsApps")));

    dirs
}

#[cfg(not(windows))]
fn adopt_path() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_read_from_what_each_tool_says() {
        let answers = [
            ("go version go1.22.1 linux/amd64", "1.22.1"),
            ("openjdk version \"21.0.2\" 2024-01-16", "21.0.2"),
            ("v22.3.0", "22.3.0"),
            ("gcc (Ubuntu 13.2.0-23ubuntu4) 13.2.0", "13.2.0"),
            ("git version 2.45.1.windows.1", "2.45.1."),
            ("something", ""),
        ];

        for (text, expected) in answers {
            assert_eq!(version(text), expected, "{text}");
        }
    }

    #[test]
    fn the_folders_an_installer_added_join_the_path_once() {
        let path = std::env::join_paths(["first"]).unwrap();
        let variable = |name: &str| (name == "HOME").then(|| "home".to_string());
        let added = joined(&path, "first;%HOME%;%NONE%;", variable).unwrap();

        assert_eq!(std::env::split_paths(&added).collect::<Vec<_>>(), ["first", "home", "%NONE%"].map(PathBuf::from));
        assert_eq!(joined(&added, "home", variable), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_appears_and_goes_with_its_program() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("synapse-tools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let mut scanner = Scanner::default();
        let path = dir.as_os_str();

        assert_eq!(scanner.scan_in(path), []);

        let program = dir.join("go");

        std::fs::write(&program, "#!/bin/sh\necho go version go1.2.3\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            scanner.scan_in(path),
            [Tool {
                name: "go".into(),
                version: "1.2.3".into()
            }]
        );

        std::fs::remove_file(program).unwrap();

        assert_eq!(scanner.scan_in(path), []);

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_answers_late_is_asked_again_soon_and_keeps_its_version() {
        let dir = crate::files::private_dir(&std::env::temp_dir()).unwrap();
        let silent = dir.join("silent");
        let ready = dir.join("ready");

        assert!(Command::new("mkfifo").arg(&silent).status().unwrap().success());
        std::fs::write(&ready, "tool 1.2.3").unwrap();

        let ask =
            |file: &Path, limit, before: Option<&Known>| Known::ask(Path::new("/bin/cat"), file.to_str().unwrap(), limit, before);
        let short = Duration::from_millis(100);

        let first = ask(&silent, short, None);
        let second = ask(&silent, short, Some(&first));
        let answered = ask(&ready, ANSWER_LIMIT, Some(&second));
        let kept = ask(&silent, short, Some(&answered));
        let failed = ask(&dir.join("missing"), ANSWER_LIMIT, Some(&answered));

        std::fs::remove_dir_all(dir).unwrap();

        assert_eq!((first.version.as_deref(), first.pause()), (None, RETRY));
        assert_eq!((second.version.as_deref(), second.pause()), (None, RETRY * 2));
        assert_eq!((answered.version.as_deref(), answered.pause()), (Some("1.2.3"), ASK_AGAIN));
        assert_eq!((kept.version.as_deref(), kept.pause()), (Some("1.2.3"), RETRY));
        assert_eq!((failed.version.as_deref(), failed.pause()), (None, ASK_AGAIN));
    }

    #[cfg(unix)]
    #[test]
    fn slow_tools_are_asked_together() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("synapse-slow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        for name in ["cargo", "git", "make", "node"] {
            std::fs::write(dir.join(name), "#!/bin/sh\n/bin/sleep 2\necho 1.0\n").unwrap();
            std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let started = Instant::now();

        assert_eq!(Scanner::default().scan_in(dir.as_os_str()).len(), 4);
        assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_does_not_run_does_not_hide_the_next_one() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("synapse-shadow-{}", std::process::id()));
        let folders = [dir.join("alias"), dir.join("real")];

        for (folder, script) in folders.iter().zip(["exit 9", "echo Python 3.12.1"]) {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("python3"), format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(folder.join("python3"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let path = std::env::join_paths(&folders).unwrap();

        assert_eq!(
            Scanner::default().scan_in(&path),
            [Tool {
                name: "python".into(),
                version: "3.12.1".into()
            }]
        );

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_aliases_of_the_store_come_after_what_is_installed() {
        let store = Path::new("Microsoft").join("WindowsApps");
        let dirs = vec![PathBuf::from("first"), store.clone(), PathBuf::from("last")];
        let found = arranged(dirs, vec!["python".into(), "first".into()]);

        assert_eq!(found, [PathBuf::from("first"), "last".into(), "python".into(), store]);
    }

    #[test]
    fn python_of_the_user_is_added_once_it_is_there() {
        let data = crate::files::private_dir(&std::env::temp_dir()).unwrap();
        let python = data.join("Programs").join("Python").join("Python312");

        assert!(python_dirs(&data).is_empty());

        std::fs::create_dir_all(&python).unwrap();
        std::fs::write(python.join("python.exe"), "").unwrap();

        assert_eq!(python_dirs(&data), [python.join("Scripts"), python]);

        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn every_probe_is_in_the_catalog() {
        let probed: Vec<&str> = PROBES.iter().map(|(name, ..)| *name).collect();
        let listed: Vec<&str> = synapse_protocol::tools::CATALOG.iter().map(|entry| entry.name).collect();

        assert_eq!(probed, listed);
    }
}
