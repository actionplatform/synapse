use std::fs::{self, File, Metadata, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::leftovers::remove;
use crate::usage::disk;

const MAX_OUTPUT_BYTES: u64 = 1 << 30;
const MAX_WORK_DIRS: u32 = 10_000;
const MAX_DENIED: u32 = 16;
const PREFIX: &str = "synapse-agent-";
const LOCK: &str = "lock";
/// An agent takes the lock of its directory within this time.
const LOCK_TIME: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 3600);
/// A file system with less than this has no room for the files of a command.
const FULL_BYTES: u64 = 16 << 20;
#[cfg(target_os = "linux")]
const MEMORY_KINDS: [u32; 2] = [0x0102_1994, 0x8584_58f6];

/// Creates a directory that only this user can open. A directory that already exists is never used.
/// Windows denies the name of a directory that is still being deleted, so a few denied names are skipped.
pub fn private_dir(parent: &Path) -> Result<PathBuf> {
    let mut builder = fs::DirBuilder::new();

    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);

    let mut denied = 0;

    for number in 0..MAX_WORK_DIRS {
        let path = parent.join(format!("{PREFIX}{}-{number}", std::process::id()));

        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) if cfg!(windows) && error.kind() == io::ErrorKind::PermissionDenied && denied < MAX_DENIED => {
                denied += 1;
            }
            Err(error) => return Err(error.into()),
        }
    }

    bail!("no free work directory in {}", parent.display())
}

/// Whether the files under `path` are kept in memory, as on a tmpfs.
#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)]
pub fn in_memory(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut found = std::mem::MaybeUninit::<libc::statfs>::uninit();

    if unsafe { libc::statfs(path.as_ptr(), found.as_mut_ptr()) } != 0 {
        return false;
    }

    MEMORY_KINDS.contains(&(unsafe { found.assume_init() }.f_type as u32))
}

#[cfg(not(target_os = "linux"))]
pub fn in_memory(_path: &Path) -> bool {
    false
}

/// Creates the work directory in `chosen` or, without one, in the temporary folder of the system. When that is in memory
/// the directory goes beside the node key, which is on a disk.
pub fn work_dir(chosen: Option<&Path>, key_file: &Path) -> Result<WorkDir> {
    if let Some(parent) = chosen {
        return WorkDir::create(parent);
    }

    let temporary = std::env::temp_dir();

    if in_memory(&temporary) {
        match WorkDir::create(&key_file.with_file_name("work")) {
            Ok(folder) => return Ok(folder),
            Err(error) => tracing::warn!("no work directory beside the node key: {error:#}"),
        }
    }

    WorkDir::create(&temporary)
}

/// The first of the folders whose file system is full.
pub fn full<'a>(folders: &[&'a Path]) -> Option<&'a Path> {
    folders.iter().copied().find(|folder| disk(folder).is_some_and(|(free, total)| total > 0 && free < FULL_BYTES))
}

/// The work directory of a running agent, deleted when dropped. Its lock tells the other agents that it is in use.
pub struct WorkDir {
    path: PathBuf,
    lock: Option<File>,
}

impl WorkDir {
    pub fn create(parent: &Path) -> Result<Self> {
        let parent = std::path::absolute(parent)?;

        fs::create_dir_all(&parent)?;

        let path = private_dir(&parent)?;
        let lock = File::create(path.join(LOCK))?;
        let _ = lock.try_lock();

        Ok(Self {
            path,
            lock: Some(lock),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        drop(self.lock.take());

        if let Err(error) = remove(&self.path, None) {
            tracing::warn!("files of the tasks stay in {}: {error}", self.path.display());
        }
    }
}

fn older(metadata: &Metadata, age: Duration) -> bool {
    metadata.modified().ok().and_then(|time| time.elapsed().ok()).is_some_and(|elapsed| elapsed >= age)
}

#[cfg(unix)]
fn same_owner(one: &Metadata, other: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    one.uid() == other.uid()
}

#[cfg(not(unix))]
fn same_owner(_one: &Metadata, _other: &Metadata) -> bool {
    true
}

fn runs(process: u32) -> bool {
    let process = Pid::from_u32(process);
    let mut system = System::new();

    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[process]), true, ProcessRefreshKind::nothing());

    system.process(process).is_some()
}

/// Whether the process that a work directory is named after is gone. The number may belong to another one by now.
fn outlived(path: &Path, metadata: &Metadata) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let process = name.strip_prefix(PREFIX).and_then(|rest| rest.split('-').next()?.parse().ok());

    older(metadata, DAY) && process.is_some_and(|process| !runs(process))
}

/// Whether the agent of a work directory is gone. Earlier versions left no lock, and Android has none.
fn abandoned(path: &Path, own: &Metadata) -> io::Result<bool> {
    let metadata = fs::symlink_metadata(path)?;

    if !metadata.is_dir() || !same_owner(&metadata, own) {
        return Ok(false);
    }

    match File::open(path.join(LOCK)) {
        Ok(lock) => match lock.try_lock() {
            Ok(()) => Ok(older(&lock.metadata()?, LOCK_TIME)),
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => Ok(outlived(path, &metadata)),
            Err(TryLockError::Error(error)) => Err(error),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(outlived(path, &metadata)),
        Err(error) => Err(error),
    }
}

/// Deletes the work directories that agents of this user left in `parent` when they were killed. `own` stays.
pub fn sweep(parent: &Path, own: &Path) {
    let Ok(metadata) = fs::symlink_metadata(own) else {
        return;
    };

    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        let path = entry.path();
        let named = entry.file_name().to_string_lossy().starts_with(PREFIX);

        if !named || path == own || !abandoned(&path, &metadata).unwrap_or(false) {
            continue;
        }

        match remove(&path, None) {
            Ok(()) => tracing::info!("deleted {}, which an earlier agent left", path.display()),
            Err(error) => tracing::warn!("files of an earlier agent stay in {}: {error}", path.display()),
        }
    }
}

/// The files a task left in its output directory. A link could point outside the sandbox, so it is refused.
pub fn outputs(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| anyhow!("bad output name"))?;
        let metadata = fs::symlink_metadata(entry.path())?;

        if metadata.is_symlink() {
            bail!("the output {name:?} is a link");
        }

        if !metadata.is_file() {
            continue;
        }

        if metadata.len() > MAX_OUTPUT_BYTES {
            bail!("the output {name:?} is too large");
        }

        files.push((name, entry.path()));
    }

    Ok(files)
}

#[cfg(test)]
mod tests {
    use synapse_runtime::{Limits, Outcome, Runtime, TaskSpec};

    use super::*;

    const LINK: &str = r#"(module
        (import "wasi_snapshot_preview1" "path_symlink"
            (func $link (param i32 i32 i32 i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "../secret")
        (data (i32.const 16) "stolen")
        (func (export "_start")
            (call $exit (call $link (i32.const 0) (i32.const 9) (i32.const 4) (i32.const 16) (i32.const 6)))))"#;

    #[test]
    fn work_directories_are_new_and_private() {
        let parent = private_dir(&std::env::temp_dir()).unwrap();
        let first = private_dir(&parent).unwrap();
        let second = private_dir(&parent).unwrap();

        assert_ne!(first, second);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            assert_eq!(fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o700);
        }

        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn a_chosen_folder_is_created_and_used() {
        let parent = private_dir(&std::env::temp_dir()).unwrap();
        let chosen = parent.join("chosen/deeper");
        let folder = work_dir(Some(&chosen), &parent.join("node.key")).unwrap();

        assert_eq!(folder.path().parent(), Some(chosen.as_path()));

        drop(folder);
        fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn files_in_memory_are_told_from_those_on_a_disk() {
        assert!(in_memory(Path::new("/dev/shm")));
        assert!(!in_memory(Path::new("/proc")));
        assert!(!in_memory(Path::new("/no/such/folder")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_file_system_is_named() {
        assert_eq!(full(&[Path::new("/proc"), Path::new("/no/such/folder")]), None);
        assert_eq!(full(&[&std::env::temp_dir()]), None);
    }

    #[test]
    fn only_directories_without_an_agent_are_swept() {
        let parent = private_dir(&std::env::temp_dir()).unwrap();
        let own = WorkDir::create(&parent).unwrap();
        let busy = WorkDir::create(&parent).unwrap();
        let old = std::time::SystemTime::now() - DAY * 2;
        let age = |path: &Path| File::options().append(true).open(path).unwrap().set_modified(old).unwrap();

        let left = |name: &str| {
            let path = parent.join(name);

            fs::create_dir(&path).unwrap();
            fs::write(path.join(LOCK), "").unwrap();

            path
        };
        let (killed, fresh, other) = (left("synapse-agent-1-900"), left("synapse-agent-1-901"), left("other"));

        age(&killed.join(LOCK));
        age(&other.join(LOCK));
        age(&busy.path().join(LOCK));

        sweep(&parent, own.path());

        assert!(!killed.exists());
        assert!(fresh.exists() && other.exists());
        assert!(own.path().exists() && busy.path().exists());

        let path = busy.path().to_path_buf();

        drop(busy);
        assert!(!path.exists());

        drop(own);
        fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_of_an_earlier_version_goes_with_its_process() {
        let parent = private_dir(&std::env::temp_dir()).unwrap();
        let own = WorkDir::create(&parent).unwrap();
        let left = |process: u32| {
            let path = parent.join(format!("{PREFIX}{process}-900"));

            fs::create_dir(&path).unwrap();
            File::open(&path).unwrap().set_modified(std::time::SystemTime::now() - DAY * 2).unwrap();

            path
        };
        let (gone, running) = (left(u32::MAX >> 1), left(std::process::id()));

        sweep(&parent, own.path());

        assert!(!gone.exists());
        assert!(running.exists());

        drop(own);
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn work_directories_are_created_while_others_are_deleted() {
        let parent = private_dir(&std::env::temp_dir()).unwrap();

        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..50 {
                        let dir = private_dir(&parent).unwrap();

                        fs::write(dir.join("result.txt"), "ok").unwrap();
                        fs::remove_dir_all(dir).unwrap();
                    }
                });
            }
        });

        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn only_regular_files_are_outputs() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();

        fs::write(dir.join("result.txt"), "ok").unwrap();
        fs::create_dir(dir.join("folder")).unwrap();

        let names: Vec<String> = outputs(&dir).unwrap().into_iter().map(|(name, _)| name).collect();

        assert_eq!(names, ["result.txt"]);

        fs::File::create(dir.join("huge")).unwrap().set_len(MAX_OUTPUT_BYTES + 1).unwrap();

        assert!(outputs(&dir).is_err());

        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_task_cannot_send_a_file_from_outside_its_directory() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let spec = TaskSpec {
            args: Vec::new(),
            input_dir: dir.join("in"),
            output_dir: dir.join("out"),
            limits: Limits::default(),
            signal: Default::default(),
            lost: Default::default(),
        };

        fs::create_dir(&spec.input_dir).unwrap();
        fs::create_dir(&spec.output_dir).unwrap();
        fs::write(dir.join("secret"), "secret").unwrap();

        let runtime = Runtime::new().unwrap();
        let module = runtime.compile(LINK.as_bytes()).unwrap();
        let report = runtime.run(&module, &spec).unwrap();

        assert_eq!(report.outcome, Outcome::Completed);
        assert_eq!(fs::read(spec.output_dir.join("stolen")).unwrap(), b"secret");
        assert!(outputs(&spec.output_dir).is_err());

        fs::remove_dir_all(dir).unwrap();
    }
}
