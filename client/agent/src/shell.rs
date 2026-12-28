use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::Path;
#[cfg(any(windows, test))]
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(windows, test))]
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use synapse_protocol::identity::create_nonce;
use synapse_runtime::{Signal, MAX_HOLD};

use crate::throttle::{self, Container};

pub const LOG_NAME: &str = "output.log";
/// Where a container finds the cache of its task.
pub const CACHE_DIR: &str = "/cache";
const STOPPED: &str = "Stopped";
const FIRST_POLL: Duration = Duration::from_millis(1);
const POLL: Duration = Duration::from_millis(100);
const SLOW_POLL: Duration = Duration::from_millis(500);
/// A command without a limit is looked at once in this part of the time it has run.
const PATIENCE: u32 = 50;
/// Docker reads no line of an environment file longer than 64 KiB.
const MAX_LINE: usize = 32 << 10;
/// Processes and threads that one container may have.
const MAX_PROCESSES: &str = "4096";
/// How much sooner than the agent Linux ends a command when the memory runs out, from 0 to 1000.
const EXPENDABLE: &str = "500";
/// How far below the agent the commands are in the queue for the processors.
#[cfg(unix)]
const NICE: libc::c_int = 5;
/// How the names begin under which the Docker client passes on the variables that a file cannot hold.
const PASSED: &str = "SYNAPSE_PASSED_";

pub struct Script<'a> {
    pub line: &'a str,
    pub image: Option<&'a str>,
    pub shell: Option<&'a str>,
    /// Takes the place of `sh`: a program and its first arguments.
    pub posix: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    pub container: String,
    pub memory_mb: u64,
    /// A folder of the machine that the container sees at `CACHE_DIR`.
    pub cache: Option<&'a Path>,
    /// Thousandths of a CPU that the command may not exceed.
    pub max_cpu_millis: Option<u64>,
}

/// Runs until the script ends, the time is over, the agent stops or `lost` is set, because the server took the task
/// back.
pub fn run(script: &Script, dir: &Path, log: &Path, timeout: Duration, lost: &AtomicBool, signal: &Signal) -> Result<String> {
    if !signal.hold() {
        return Ok(STOPPED.to_string());
    }

    if let Some(image) = script.image.filter(|image| image.starts_with('-')) {
        bail!("{image:?} is not an image name");
    }

    let file = File::create(log)?;

    let paced = || signal.pace().into_iter().chain(script.max_cpu_millis).min();
    let pace = paced();

    let mut command = match script.image {
        Some(image) => docker(script, image, dir, pace)?,
        None => shell(script)?,
    };

    prepare(dir);
    isolate(&mut command);

    let mark = script.image.is_none().then(create_nonce);

    if let Some(mark) = &mark {
        command.env(throttle::MARK, mark);
    }

    command.current_dir(dir).stdin(Stdio::null()).stdout(file.try_clone()?).stderr(file);

    let mut child = command.spawn()?;
    let mut tree = Tree::of(&child, mark.as_deref());
    let mut container = Container::new(&script.container, pace);
    let started = Instant::now();
    let mut paused = None;
    let mut wait = FIRST_POLL;

    loop {
        if let Some(status) = child.try_wait()? {
            let outcome = match status.code() {
                Some(0) => "Completed".to_string(),
                Some(code) => format!("exit code {code}"),
                None => "killed by signal".to_string(),
            };

            return Ok(outcome);
        }

        match script.image {
            Some(_) => container.keep(paced()),
            None => tree.keep(&child, paced()),
        }

        paused = signal.paused().then(|| paused.unwrap_or_else(Instant::now));

        let ended = if lost.load(Ordering::Relaxed) {
            Some("Cancelled")
        } else if signal.stopped() || paused.is_some_and(|since| since.elapsed() >= MAX_HOLD) {
            Some(STOPPED)
        } else if started.elapsed() >= timeout {
            Some("TimedOut")
        } else {
            None
        };

        if let Some(outcome) = ended {
            tree.kill(&mut child);

            if script.image.is_some() {
                let mut remove = Command::new("docker");
                hide(&mut remove);

                let _ = remove.args(["rm", "-f", &script.container]).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }

            return Ok(outcome.to_string());
        }

        let most = match paced() {
            Some(_) => POLL,
            None => (started.elapsed() / PATIENCE).clamp(POLL, SLOW_POLL),
        };

        signal.idle(wait);
        wait = (wait * 2).min(most);
    }
}

/// Whether an environment file of Docker can hold the variable.
fn fits_file(key: &str, value: &str) -> bool {
    !key.is_empty()
        && !key.starts_with('#')
        && !key.contains(char::is_whitespace)
        && !value.contains(['\n', '\r'])
        && key.len() + value.len() < MAX_LINE
}

/// Whether a shell can export a variable with this name.
fn exportable(name: &str) -> bool {
    name.starts_with(|letter: char| letter.is_ascii_alphabetic() || letter == '_')
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Gives the variables to the container in a file beside `dir`, so they neither show in the process list nor change the
/// Docker client, which reads names such as `PATH` and `DOCKER_HOST`. The client passes on only those a file cannot hold,
/// under names that mean nothing to it, and the shell in the container gives them their own names back.
fn docker(script: &Script, image: &str, dir: &Path, pace: Option<u64>) -> Result<Command> {
    let (filed, passed): (Vec<_>, Vec<_>) = script.env.iter().partition(|(key, value)| fits_file(key, value));

    if let Some((key, _)) = passed.iter().find(|(key, _)| !exportable(key)) {
        bail!("the variable {key:?} cannot be given to a container");
    }

    let lines: String = filed.iter().map(|(key, value)| format!("{key}={value}\n")).collect();
    let file = dir.with_extension("env");

    fs::write(&file, lines)?;

    let mut command = Command::new("docker");

    command
        .env_remove("SYNAPSE_TOKEN")
        .args(["run", "--rm", "--log-driver", "none", "--name", &script.container, "-w", "/work", "-v"])
        .arg(format!("{}:/work", dir.display()));

    if let Some(cache) = script.cache {
        command.arg("-v").arg(format!("{}:{CACHE_DIR}", cache.display()));
    }

    command.args(["--pids-limit", MAX_PROCESSES, "--oom-score-adj", EXPENDABLE]);

    if script.memory_mb > 0 {
        command.arg("--memory").arg(format!("{}m", script.memory_mb));
    }

    if pace.is_some() {
        command.args(["--cpu-period", &throttle::period(), "--cpu-quota", &throttle::quota(pace)]);
    }

    command.arg("--env-file").arg(&file);

    let mut line = String::new();

    for (number, (key, value)) in passed.into_iter().enumerate() {
        let name = format!("{PASSED}{number}");

        command.env(&name, value).arg("-e").arg(&name);
        line.push_str(&format!("export {key}=\"${name}\"; unset {name}\n"));
    }

    line.push_str(script.line);
    command.args([image, "sh", "-ec", &line]);

    Ok(command)
}

fn shell(script: &Script) -> Result<Command> {
    let mut command = match script.shell {
        None | Some("sh") => match script.posix {
            [program, first @ ..] => {
                let mut command = Command::new(program);
                command.args(first).arg("-c").arg(script.line);

                command
            }
            [] => posix(script.line)?,
        },
        Some("cmd") => cmd(script.line)?,
        Some(other) => bail!("unknown shell {other:?}"),
    };

    command.env_remove("SYNAPSE_TOKEN").envs(script.env);

    Ok(command)
}

#[cfg(unix)]
pub fn posix(line: &str) -> Result<Command> {
    let mut command = Command::new("sh");
    command.arg("-c").arg(line);

    Ok(command)
}

#[cfg(windows)]
pub fn posix(line: &str) -> Result<Command> {
    let mut command = if let Some(busybox) = program("busybox.exe") {
        let mut command = Command::new(busybox);
        command.arg("sh");

        command
    } else if let Some(sh) = program("sh.exe") {
        Command::new(sh)
    } else {
        bail!("no POSIX shell: install the agent again, or put busybox.exe beside synapse.exe");
    };

    command.arg("-c").arg(line);

    Ok(command)
}

/// Looks beside the agent first, then in the PATH.
#[cfg(windows)]
fn program(name: &str) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|path| path.parent().map(Path::to_path_buf));
    let path = std::env::var_os("PATH").unwrap_or_default();

    beside.into_iter().chain(std::env::split_paths(&path)).map(|dir| dir.join(name)).find(|file| file.is_file())
}

#[cfg(unix)]
fn cmd(_line: &str) -> Result<Command> {
    bail!("shell cmd needs a Windows agent")
}

#[cfg(windows)]
fn cmd(line: &str) -> Result<Command> {
    use std::os::windows::process::CommandExt;

    let mut command = Command::new("cmd");
    command.arg("/C").raw_arg(line);

    Ok(command)
}

/// Gives scripts the `/tmp` they expect, on the drive of the task.
#[cfg(windows)]
fn prepare(dir: &Path) {
    if let Some(root) = dir.ancestors().last() {
        let _ = fs::create_dir(root.join("tmp"));
    }
}

#[cfg(unix)]
fn prepare(_dir: &Path) {}

#[cfg(unix)]
fn isolate(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    command.process_group(0);

    unsafe {
        command.pre_exec(|| {
            give_way();

            Ok(())
        });
    }
}

/// Puts the agent before its commands, so that a busy machine still sends the heartbeats. Runs between the fork and the
/// start of the program, where only plain system calls are safe.
#[cfg(unix)]
fn give_way() {
    unsafe { libc::nice(NICE) };

    #[cfg(target_os = "linux")]
    unsafe {
        let file = libc::open(c"/proc/self/oom_score_adj".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);

        if file >= 0 {
            libc::write(file, EXPENDABLE.as_ptr().cast(), EXPENDABLE.len());
            libc::close(file);
        }
    }
}

/// Puts the agent before its commands, so that a busy machine still sends the heartbeats.
#[cfg(windows)]
fn isolate(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

    command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
}

/// Keeps a program started by the desktop app from opening a console window.
#[cfg(windows)]
pub fn hide(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(unix)]
pub fn hide(_command: &mut Command) {}

/// The processes a command started, killed together.
#[cfg(unix)]
struct Tree(throttle::Throttle);

#[cfg(unix)]
impl Tree {
    fn of(child: &Child, mark: Option<&str>) -> Self {
        Self(throttle::Throttle::new(child, mark))
    }

    fn keep(&mut self, child: &Child, pace: Option<u64>) {
        self.0.keep(child, pace);
    }

    fn kill(&mut self, child: &mut Child) {
        self.0.kill();

        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The processes a command started, killed together. A job object also holds those whose parent has ended.
#[cfg(windows)]
struct Tree {
    job: Option<std::os::windows::io::OwnedHandle>,
    pace: Option<u64>,
}

#[cfg(windows)]
impl Tree {
    fn of(child: &Child, _mark: Option<&str>) -> Self {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};

        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };

        if job.is_null() {
            return Self {
                job: None,
                pace: None,
            };
        }

        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let held = unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } != 0;

        Self {
            job: held.then_some(job),
            pace: None,
        }
    }

    /// Caps the job, in ten-thousandths of the processor time of the whole machine.
    fn keep(&mut self, _child: &Child, pace: Option<u64>) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            JobObjectCpuRateControlInformation, SetInformationJobObject, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
            JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
        };

        let Some(job) = self.job.as_ref().filter(|_| pace != self.pace) else {
            return;
        };

        let cores = thread::available_parallelism().map_or(1, |cores| cores.get()) as u64;
        let rate = pace.map_or(10_000, |millis| (millis * 10 / cores).clamp(1, 10_000)) as u32;
        let flags = if pace.is_some() { JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP } else { 0 };

        let control = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
            ControlFlags: flags,
            Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: rate },
        };

        let set = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectCpuRateControlInformation,
                (&raw const control).cast(),
                size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
            )
        };

        if set != 0 {
            self.pace = pace;
        }
    }

    fn kill(&self, child: &mut Child) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;

        let mut taskkill = Command::new("taskkill");
        hide(&mut taskkill);

        let _ = taskkill.args(["/T", "/F", "/PID", &child.id().to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();

        if let Some(job) = &self.job {
            unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
        }

        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("synapse-shell-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir
    }

    fn execute(name: &str, line: &str, shell: Option<&str>, timeout_secs: u64) -> (String, String) {
        execute_with(name, line, shell, timeout_secs, &Signal::default())
    }

    fn execute_with(name: &str, line: &str, shell: Option<&str>, timeout_secs: u64, signal: &Signal) -> (String, String) {
        let dir = work(name);
        let log = std::env::temp_dir().join(format!("synapse-shell-{}-{name}.log", std::process::id()));
        let env =
            BTreeMap::from([("SYNAPSE_SHARD".to_string(), "2".to_string()), ("SYNAPSE_SHARDS".to_string(), "4".to_string())]);
        let script = Script {
            line,
            image: None,
            shell,
            posix: &[],
            env: &env,
            container: String::new(),
            memory_mb: 0,
            cache: None,
            max_cpu_millis: None,
        };

        let timeout = Duration::from_secs(timeout_secs);
        let outcome = run(&script, &dir, &log, timeout, &AtomicBool::new(false), signal).unwrap();
        let text = String::from_utf8_lossy(&fs::read(&log).unwrap()).replace("\r\n", "\n");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&log);

        (outcome, text.trim().to_string())
    }

    fn check(name: &str, line: &str, expected: &str) {
        let (outcome, text) = execute(name, line, None, 60);

        assert_eq!((outcome.as_str(), text.as_str()), ("Completed", expected), "{line}");
    }

    #[test]
    fn sleeps() {
        let started = Instant::now();

        check("sleep", "sleep 1 && echo awake", "awake");
        assert!(started.elapsed() >= Duration::from_secs(1));
    }

    #[test]
    fn a_short_command_is_not_kept_waiting() {
        let fastest = (0..5)
            .map(|_| {
                let started = Instant::now();
                execute("short", "exit 0", None, 60);

                started.elapsed()
            })
            .min();

        assert!(fastest.is_some_and(|fastest| fastest < Duration::from_millis(90)), "{fastest:?}");
    }

    #[cfg(unix)]
    #[test]
    fn commands_come_after_the_agent() {
        let own = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };

        check("nice", "ps -o nice= -p $$", &(own + NICE).min(19).to_string());

        #[cfg(target_os = "linux")]
        check("expendable", "cat /proc/self/oom_score_adj", EXPENDABLE);
    }

    #[test]
    fn expands_variables() {
        check("variables", "echo \"shard $SYNAPSE_SHARD/${SYNAPSE_SHARDS} $((SYNAPSE_SHARD * 3))\"", "shard 2/4 6");
    }

    #[test]
    fn substitutes_commands() {
        check("substitution", "name=$(hostname) && test -n \"$name\" && echo \"ok $(echo in)\"", "ok in");
    }

    #[test]
    fn pipes_commands() {
        check("pipe", "printf 'b\\na\\nc\\n' | sort | head -n 2 | tr '\\n' '-'", "a-b-");
        check("large-pipe", "seq 1 200000 | while read -r n; do echo $n; done | tail -n 1", "200000");
    }

    #[test]
    fn runs_the_usual_tools() {
        check("text", "echo 'one two' | grep -E 'o.e' | sed 's/two/2/' | awk '{print $2, $1}'", "2 one");
        check("files", "mkdir -p d/e && touch d/e/a.txt && find d -name '*.txt' | xargs -n1 basename", "a.txt");
        check("null", "echo hidden > /dev/null && echo seen", "seen");
        check("tmp", "f=/tmp/synapse-check-$$ && echo kept > $f && cat $f && rm $f", "kept");
        check("gzip", "echo packed > g && gzip g && gunzip g.gz && cat g", "packed");
    }

    #[test]
    fn runs_scripts_and_extends_the_path() {
        check(
            "path",
            "mkdir bin && printf '#!/bin/sh\\necho mine $1\\n' > bin/mine && chmod +x bin/mine && export PATH=\"$PWD/bin:$PATH\" && mine x && ./bin/mine y | cat",
            "mine x\nmine y",
        );
    }

    #[test]
    fn reports_exit_codes() {
        assert_eq!(execute("exit", "exit 7", None, 60).0, "exit code 7");
        assert_eq!(execute("nested-exit", "sh -c 'exit 3'", None, 60).0, "exit code 3");
        assert_eq!(execute("missing", "synapse-no-such-command", None, 60).0, "exit code 127");
        assert_eq!(execute("and", "false && echo no", None, 60), ("exit code 1".into(), "".into()));
    }

    #[test]
    fn a_limited_command_works_more_slowly() {
        let line = "i=0; while :; do i=$((i+1)); [ $((i % 500)) -eq 0 ] && echo $i; done";
        let count = |name: &str, pace| {
            let signal = Signal::default();
            signal.set_pace(pace);

            let (outcome, text) = execute_with(name, line, None, 6, &signal);

            assert_eq!(outcome, "TimedOut");

            text.lines().last().and_then(|last| last.parse::<u64>().ok()).unwrap_or(0)
        };

        let limited = count("limited", Some(200));
        let free = count("free", None);

        assert!(limited > 0 && limited * 2 < free, "{limited} against {free}");
    }

    #[test]
    fn kills_the_whole_tree_on_timeout() {
        let marker = std::env::temp_dir().join(format!("synapse-tree-{}", std::process::id()));
        let _ = fs::remove_file(&marker);
        let path = marker.display().to_string().replace('\\', "/");
        let line = format!("(sh -c 'sleep 6; echo late > \"{path}\"' &); sh -c 'sleep 60 | cat'");
        let started = Instant::now();

        assert_eq!(execute("timeout", &line, None, 2).0, "TimedOut");
        assert!(started.elapsed() < Duration::from_secs(6));

        thread::sleep(Duration::from_secs(8));
        assert!(!marker.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kills_a_process_in_a_session_of_its_own() {
        let marker = std::env::temp_dir().join(format!("synapse-session-{}", std::process::id()));
        let _ = fs::remove_file(&marker);
        let path = marker.display();
        let late = format!("sleep 4; echo late > {path}");
        let line = format!("(setsid sh -c '{late}' &); setsid env -i PATH=\"$PATH\" sh -c '{late}' & sleep 60");

        assert_eq!(execute("session", &line, None, 1).0, "TimedOut");

        thread::sleep(Duration::from_secs(5));

        assert!(!marker.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_shell_goes_on_to_its_next_command_when_it_is_killed() {
        let marker = std::env::temp_dir().join(format!("synapse-next-{}", std::process::id()));
        let _ = fs::remove_file(&marker);
        let path = marker.display();
        let line = format!(
            "i=0; while [ $i -lt 50 ]; do setsid sh -c 'sleep 60; echo next >> {path}' & i=$((i+1)); done; echo started; wait"
        );

        assert_eq!(execute("next", &line, None, 3), ("TimedOut".into(), "started".into()));

        thread::sleep(Duration::from_millis(500));

        assert!(!marker.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_session_of_its_own_works_as_slowly_as_its_command() {
        let line = "setsid sh -c 'i=0; while :; do i=$((i+1)); [ $((i % 500)) -eq 0 ] && echo $i; done' & wait";
        let count = |name: &str, pace| {
            let signal = Signal::default();
            signal.set_pace(pace);

            let (outcome, text) = execute_with(name, line, None, 4, &signal);

            assert_eq!(outcome, "TimedOut");

            text.lines().last().and_then(|last| last.parse::<u64>().ok()).unwrap_or(0)
        };

        let limited = count("session-limited", Some(200));
        let free = count("session-free", None);

        assert!(limited > 0 && limited * 2 < free, "{limited} against {free}");
    }

    #[test]
    fn stops_when_the_task_is_taken_back() {
        let dir = work("lost");
        let log = dir.with_extension("log");
        let variables = BTreeMap::new();
        let lost = AtomicBool::new(false);
        let started = Instant::now();
        let script = Script {
            line: "sleep 60",
            image: None,
            shell: None,
            posix: &[],
            env: &variables,
            container: String::new(),
            memory_mb: 0,
            cache: None,
            max_cpu_millis: None,
        };

        let outcome = thread::scope(|scope| {
            let running = scope.spawn(|| run(&script, &dir, &log, Duration::from_secs(60), &lost, &Signal::default()).unwrap());

            thread::sleep(Duration::from_millis(500));
            lost.store(true, Ordering::Relaxed);

            running.join().unwrap()
        });

        assert_eq!(outcome, "Cancelled");
        assert!(started.elapsed() < Duration::from_secs(30));

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&log);
    }

    #[test]
    fn a_stop_kills_the_whole_tree_and_starts_nothing_else() {
        let dir = work("stop");
        let log = dir.with_extension("log");
        let marker = dir.join("late");
        let variables = BTreeMap::new();
        let signal = Signal::default();
        let lost = AtomicBool::new(false);
        let started = Instant::now();
        let script = Script {
            line: "(sh -c 'sleep 3; echo late > late' &); sleep 60",
            image: None,
            shell: None,
            posix: &[],
            env: &variables,
            container: String::new(),
            memory_mb: 0,
            cache: None,
            max_cpu_millis: None,
        };
        let execute = || run(&script, &dir, &log, Duration::from_secs(60), &lost, &signal).unwrap();

        thread::scope(|scope| {
            let running = scope.spawn(execute);

            thread::sleep(Duration::from_millis(500));
            signal.stop();

            assert_eq!(running.join().unwrap(), "Stopped");
        });

        assert!(started.elapsed() < Duration::from_secs(3));

        fs::remove_file(&log).unwrap();

        assert_eq!(execute(), "Stopped");
        assert!(!log.exists());

        thread::sleep(Duration::from_secs(4));

        assert!(!marker.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_variables_of_a_container_reach_neither_the_process_list_nor_the_client() {
        let dir = work("container");
        let variables = BTreeMap::from(
            [("API_KEY", "s3cret"), ("CERT", "two\nlines"), ("DOCKER_HOST", "tcp://docker:2375"), ("PATH", ".:\n")]
                .map(|(key, value)| (key.to_string(), value.to_string())),
        );
        let script = Script {
            line: "true",
            image: Some("alpine"),
            shell: None,
            posix: &[],
            env: &variables,
            container: "name".into(),
            memory_mb: 0,
            cache: None,
            max_cpu_millis: None,
        };
        let command = docker(&script, "alpine", &dir, Some(1500)).unwrap();
        let args: Vec<_> = command.get_args().map(|arg| arg.to_string_lossy()).collect();
        let given: Vec<_> = command.get_envs().filter(|(_, value)| value.is_some()).map(|(key, _)| key).collect();
        let file = dir.with_extension("env");

        assert!(args.windows(2).any(|pair| pair[0] == "--env-file" && pair[1] == file.to_string_lossy()));
        assert!(args.windows(2).any(|pair| pair == ["-e", "SYNAPSE_PASSED_0"]));
        assert!(args.windows(2).any(|pair| pair == ["--log-driver", "none"]));
        assert!(!args.iter().any(|arg| arg.contains("s3cret") || arg.contains("lines")));
        assert_eq!(given, ["SYNAPSE_PASSED_0", "SYNAPSE_PASSED_1"]);
        assert_eq!(fs::read_to_string(&file).unwrap(), "API_KEY=s3cret\nDOCKER_HOST=tcp://docker:2375\n");
        assert!(args.windows(2).any(|pair| pair == ["--pids-limit", MAX_PROCESSES]));
        assert!(args.windows(2).any(|pair| pair == ["--oom-score-adj", EXPENDABLE]));

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&file);
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_of_many_lines_comes_back_under_its_own_name() {
        let dir = work("passed");
        let variables = BTreeMap::from([("CERT".to_string(), "two\n$HOME \"lines\"".to_string())]);
        let mut script = Script {
            line: "printf %s \"$CERT|$SYNAPSE_PASSED_0\"",
            image: Some("alpine"),
            shell: None,
            posix: &[],
            env: &variables,
            container: "name".into(),
            memory_mb: 0,
            cache: None,
            max_cpu_millis: None,
        };
        let command = docker(&script, "alpine", &dir, None).unwrap();
        let given = command.get_envs().filter_map(|(key, value)| Some((key, value?)));
        let shown = Command::new("sh").arg("-ec").arg(command.get_args().last().unwrap()).envs(given).output().unwrap();

        assert_eq!(String::from_utf8_lossy(&shown.stdout), "two\n$HOME \"lines\"|");

        let unsafe_name = BTreeMap::from([("A; id #".to_string(), "two\nlines".to_string())]);

        script.env = &unsafe_name;

        assert!(docker(&script, "alpine", &dir, None).is_err());

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(dir.with_extension("env"));
    }

    #[cfg(unix)]
    #[test]
    fn a_task_in_a_container_never_chooses_the_docker_client() {
        use std::os::unix::fs::PermissionsExt;

        let dir = work("client");
        let log = dir.with_extension("log");
        let fake = dir.join("docker");
        let variables = BTreeMap::from([("PATH".to_string(), ".:\n".to_string())]);

        fs::write(&fake, "#!/bin/sh\n/usr/bin/touch chosen\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();

        let script = Script {
            line: "true",
            image: Some("synapse.invalid/none"),
            shell: None,
            posix: &[],
            env: &variables,
            container: "synapse-client-test".into(),
            memory_mb: 0,
            cache: None,
            max_cpu_millis: None,
        };
        let _ = run(&script, &dir, &log, Duration::from_secs(10), &AtomicBool::new(false), &Signal::default());
        let chosen = dir.join("chosen").exists();

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&log);
        let _ = fs::remove_file(dir.with_extension("env"));

        assert!(!chosen);
    }

    #[test]
    fn refuses_an_unknown_shell() {
        let env = BTreeMap::new();
        let script = Script {
            line: "true",
            image: None,
            shell: Some("fish"),
            posix: &[],
            env: &env,
            container: String::new(),
            memory_mb: 0,
            cache: None,
            max_cpu_millis: None,
        };

        assert!(shell(&script).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn keeps_the_windows_interpreter_on_request() {
        assert_eq!(
            execute("cmd", "if defined SYNAPSE_SHARD echo %SYNAPSE_SHARD%", Some("cmd"), 60),
            ("Completed".into(), "2".into())
        );
        assert_eq!(execute("cmd-exit", "exit 5", Some("cmd"), 60).0, "exit code 5");
    }

    #[cfg(unix)]
    #[test]
    fn a_command_takes_no_more_cpu_than_its_task_allows() {
        let dir = work("capped");
        let log = dir.with_extension("log");
        let env = BTreeMap::new();

        let count = |max_cpu_millis: Option<u64>| {
            let script = Script {
                line: "i=0; while :; do i=$((i+1)); [ $((i % 500)) -eq 0 ] && echo $i; done",
                image: None,
                shell: Some("sh"),
                posix: &[],
                env: &env,
                container: String::new(),
                memory_mb: 0,
                cache: None,
                max_cpu_millis,
            };
            let outcome = run(&script, &dir, &log, Duration::from_secs(5), &AtomicBool::new(false), &Signal::default()).unwrap();

            assert_eq!(outcome, "TimedOut");

            let text = fs::read_to_string(&log).unwrap();

            text.lines().last().and_then(|last| last.parse::<u64>().ok()).unwrap_or(0)
        };

        let capped = count(Some(200));
        let free = count(None);

        assert!(capped > 0 && capped * 2 < free, "{capped} with 0.2 CPUs against {free}");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&log);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_the_windows_interpreter_elsewhere() {
        assert!(cmd("dir").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_given_shell_takes_the_place_of_sh_whatever_the_path_of_the_task() {
        let dir = work("given");
        let log = dir.with_extension("log");
        let env = BTreeMap::from([("PATH".to_string(), "/nowhere".to_string())]);
        let posix = ["/bin/echo".to_string(), "given".to_string()];
        let script = Script {
            line: "exit 3",
            image: None,
            shell: None,
            posix: &posix,
            env: &env,
            container: String::new(),
            memory_mb: 0,
            cache: None,
            max_cpu_millis: None,
        };

        let outcome = run(&script, &dir, &log, Duration::from_secs(60), &AtomicBool::new(false), &Signal::default()).unwrap();
        let text = fs::read_to_string(&log).unwrap();

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&log);

        assert_eq!((outcome.as_str(), text.trim()), ("Completed", "given -c exit 3"));
    }
}
