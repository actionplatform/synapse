use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Result};
use sha2::{Digest, Sha256};
use synapse_core::artifacts::batches;
use synapse_protocol::project::{Project, ProjectFile};

use crate::cache::{share, unused_for};
use crate::server::Server;
use crate::usage::disk;

const CACHE_BYTES: u64 = 2 << 30;
/// The time of a file is its last use, written again after this long.
const TOUCH: Duration = Duration::from_secs(3600);
const LOOK: Duration = Duration::from_secs(1);
/// The clocks of file systems are at least this exact.
const SETTLED: Duration = Duration::from_secs(2);
const PART: &str = "part-";

/// What a file looked like when its content was checked.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    bytes: u64,
    changed: Duration,
}

impl Stamp {
    /// Nothing for a file whose next change could have the same time.
    fn of(metadata: &Metadata) -> Option<Self> {
        let changed = changed(metadata)?;
        let settled = SystemTime::now().duration_since(UNIX_EPOCH + changed).is_ok_and(|age| age > SETTLED);

        settled.then_some(Self {
            bytes: metadata.len(),
            changed,
        })
    }
}

#[cfg(unix)]
fn changed(metadata: &Metadata) -> Option<Duration> {
    use std::os::unix::fs::MetadataExt;

    Some(Duration::new(metadata.ctime().try_into().ok()?, metadata.ctime_nsec().try_into().ok()?))
}

/// Only the time that a program can set is known here, so every use reads the file again.
#[cfg(not(unix))]
fn changed(_metadata: &Metadata) -> Option<Duration> {
    None
}

/// The files of projects on this machine, by digest, so the next task downloads only what changed.
pub struct Projects {
    dir: PathBuf,
    limit: u64,
    names: AtomicU64,
    /// The files that this process checked, which it does not read again before they change.
    checked: Mutex<HashMap<String, Stamp>>,
    /// The projects that a task is downloading.
    loading: Mutex<HashSet<String>>,
    loaded: Condvar,
    grown: AtomicBool,
}

/// The right to download a project, until it is dropped.
struct Turn<'a> {
    projects: &'a Projects,
    sha: &'a str,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.projects.loading().remove(self.sha);
        self.projects.loaded.notify_all();
    }
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn wanted(lost: &AtomicBool) -> Result<()> {
    ensure!(!lost.load(Ordering::Relaxed), "the server took the task back");

    Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Every file of the folder with the time of its last use and its size.
fn files(dir: &Path) -> Vec<(SystemTime, u64, PathBuf)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;

            Some((metadata.modified().ok()?, metadata.len(), entry.path()))
        })
        .collect()
}

/// Deletes the files of projects that no task used for `age`.
pub fn forget(dir: &Path, age: Duration) {
    for (used, _, path) in files(dir) {
        if unused_for(used, age) {
            let _ = fs::remove_file(path);
        }
    }

    let _ = fs::remove_dir(dir);
}

impl Projects {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            limit: CACHE_BYTES,
            names: AtomicU64::new(0),
            checked: Mutex::default(),
            loading: Mutex::default(),
            loaded: Condvar::new(),
            grown: AtomicBool::new(true),
        }
    }

    fn checked(&self) -> MutexGuard<'_, HashMap<String, Stamp>> {
        self.checked.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn loading(&self) -> MutexGuard<'_, HashSet<String>> {
        self.loading.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Opens a kept file whose content is still the one of its digest.
    fn open(&self, sha: &str) -> Option<File> {
        let path = self.dir.join(sha);
        let mut file = File::open(&path).ok()?;
        let metadata = file.metadata().ok()?;
        let seen = Stamp::of(&metadata);

        if seen.is_none() || seen != self.checked().get(sha).copied() {
            let mut hash = Sha256::new();

            io::copy(&mut file, &mut hash).ok()?;

            if hex::encode(hash.finalize()) != sha {
                return None;
            }

            file.rewind().ok()?;

            if let Some(seen) = seen {
                self.checked().insert(sha.to_string(), seen);
            }
        }

        if metadata.modified().is_ok_and(|used| unused_for(used, TOUCH)) {
            let _ = File::options().append(true).open(path).and_then(|file| file.set_modified(SystemTime::now()));
        }

        Some(file)
    }

    fn load(&self, sha: &str) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();

        self.open(sha)?.read_to_end(&mut bytes).ok()?;

        Some(bytes)
    }

    fn store(&self, sha: &str, bytes: &[u8]) -> Result<()> {
        ensure!(digest(bytes) == sha, "the server sent another content for the file {sha}");

        let part = self.dir.join(format!("{PART}{}-{}", std::process::id(), self.names.fetch_add(1, Ordering::Relaxed)));
        let path = self.dir.join(sha);

        fs::create_dir_all(&self.dir)?;
        fs::write(&part, bytes)?;

        if let Err(error) = fs::rename(&part, &path) {
            let _ = fs::remove_file(part);

            return self.open(sha).map(drop).ok_or_else(|| error.into());
        }

        self.grown.store(true, Ordering::Relaxed);

        Ok(())
    }

    fn fetch(&self, server: &Server, project: &str, file: &ProjectFile) -> Result<Vec<u8>> {
        let Some(bytes) = server.read_files(project, std::slice::from_ref(&file.sha))?.pop() else {
            bail!("the server did not send {:?}", file.path);
        };

        self.store(&file.sha, &bytes)?;

        Ok(bytes)
    }

    /// The bytes of a file of a project, from this machine or from the server.
    pub fn read(&self, server: &Server, project: &str, file: &ProjectFile) -> Result<Vec<u8>> {
        match self.load(&file.sha) {
            Some(bytes) => Ok(bytes),
            None => self.fetch(server, project, file),
        }
    }

    fn missing<'a>(&self, project: &'a Project) -> Vec<&'a ProjectFile> {
        let mut seen = HashSet::new();

        project.files.iter().filter(|file| seen.insert(file.sha.as_str()) && !self.dir.join(&file.sha).is_file()).collect()
    }

    /// The project, when this machine has it and all its files.
    fn kept(&self, sha: &str) -> Option<Project> {
        let project = serde_json::from_slice(&self.load(sha)?).ok()?;

        self.missing(&project).is_empty().then_some(project)
    }

    /// Waits until no other task downloads the project.
    fn turn<'a>(&'a self, sha: &'a str, lost: &AtomicBool) -> Result<Turn<'a>> {
        let mut loading = self.loading();

        while loading.contains(sha) {
            loading = self.loaded.wait_timeout(loading, LOOK).unwrap_or_else(|poisoned| poisoned.into_inner()).0;

            wanted(lost)?;
        }

        loading.insert(sha.to_string());

        Ok(Turn {
            projects: self,
            sha,
        })
    }

    /// Downloads what this machine does not have of a project.
    fn download(&self, server: &Server, sha: &str, lost: &AtomicBool) -> Result<Project> {
        let _turn = self.turn(sha, lost)?;

        let bytes = match self.load(sha) {
            Some(bytes) => bytes,
            None => {
                let bytes = server.get_module(sha)?;

                self.store(sha, &bytes)?;

                bytes
            }
        };
        let project: Project = serde_json::from_slice(&bytes)?;

        project.check()?;

        for batch in batches(&self.missing(&project)) {
            wanted(lost)?;

            let shas: Vec<String> = batch.iter().map(|file| file.sha.clone()).collect();

            for (name, bytes) in shas.iter().zip(server.read_files(sha, &shas)?) {
                self.store(name, &bytes)?;
            }
        }

        Ok(project)
    }

    /// Rebuilds the folder of a project in `work`, which is empty.
    pub fn prepare(&self, server: &Server, sha: &str, work: &Path, lost: &AtomicBool) -> Result<Project> {
        let project = match self.kept(sha) {
            Some(project) => project,
            None => self.download(server, sha, lost)?,
        };

        project.check()?;

        let mut folders = HashSet::new();

        for file in &project.files {
            wanted(lost)?;

            let path = work.join(&file.path);

            if let Some(parent) = Path::new(&file.path).parent().filter(|parent| folders.insert(*parent)) {
                fs::create_dir_all(work.join(parent))?;
            }

            match self.open(&file.sha) {
                Some(mut kept) => {
                    io::copy(&mut kept, &mut File::create(&path)?)?;
                }
                None => fs::write(&path, self.fetch(server, sha, file)?)?,
            }

            if file.executable {
                set_executable(&path)?;
            }
        }

        if self.grown.swap(false, Ordering::Relaxed) {
            self.trim();
        }

        Ok(project)
    }

    /// Deletes the files used longest ago until the rest fits.
    fn trim(&self) {
        let mut files = files(&self.dir);
        let mut size: u64 = files.iter().map(|(_, size, _)| size).sum();
        let limit = share(self.limit, disk(&self.dir).map(|(free, _)| free), size);

        files.sort();

        for (_, bytes, path) in files {
            if size <= limit {
                return;
            }

            if fs::remove_file(&path).is_ok() {
                size -= bytes;

                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    self.checked().remove(name);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use synapse_protocol::cluster;
    use synapse_protocol::Client;

    use super::*;
    use crate::files::private_dir;

    fn nowhere() -> Server {
        Server::new(Client::new("http://127.0.0.1:1", &cluster::create_token()).unwrap()).unwrap()
    }

    fn keep(projects: &Projects, count: usize) -> String {
        let files = (0..count).map(|number| {
            let bytes = format!("{number}\n").repeat(1000).into_bytes();
            let sha = digest(&bytes);

            projects.store(&sha, &bytes).unwrap();

            ProjectFile {
                path: format!("src/{}/{number}.txt", number % 50),
                sha,
                size: bytes.len() as u64,
                executable: number == 0,
            }
        });
        let text = serde_json::to_vec(&Project {
            files: files.collect(),
        })
        .unwrap();
        let sha = digest(&text);

        projects.store(&sha, &text).unwrap();

        sha
    }

    #[test]
    fn a_project_is_rebuilt_after_a_restart_without_the_server() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let sha = keep(&Projects::new(dir.join("files")), 60);
        let projects = Projects::new(dir.join("files"));

        for work in ["one", "two"] {
            let work = dir.join(work);

            fs::create_dir(&work).unwrap();

            let project = projects.prepare(&nowhere(), &sha, &work, &AtomicBool::new(false)).unwrap();

            assert_eq!(project.files.len(), 60);
            assert_eq!(fs::read_to_string(work.join("src/7/57.txt")).unwrap(), "57\n".repeat(1000));

            fs::write(work.join("src/7/57.txt"), "changed by the task").unwrap();
        }

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_task_at_a_time_downloads_a_project() {
        let projects = Projects::new(PathBuf::new());
        let lost = AtomicBool::new(true);
        let turn = projects.turn("sha", &AtomicBool::new(false)).unwrap();

        assert!(projects.turn("other", &lost).is_ok());
        assert!(projects.turn("sha", &lost).is_err());

        drop(turn);
        assert!(projects.turn("sha", &lost).is_ok());
    }

    #[test]
    fn content_that_is_not_the_one_of_the_digest_is_refused() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let projects = Projects::new(dir.join("files"));

        assert!(projects.store(&digest(b"content"), b"other").is_err());
        assert!(projects.load(&digest(b"content")).is_none());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_changed_file_of_the_cache_is_not_used() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let projects = Projects::new(dir.join("files"));
        let sha = digest(b"content");

        projects.store(&sha, b"content").unwrap();
        assert_eq!(projects.load(&sha).unwrap(), b"content");

        fs::write(dir.join("files").join(&sha), "changed").unwrap();
        assert!(projects.load(&sha).is_none());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_cache_forgets_what_was_used_longest_ago() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let mut projects = Projects::new(dir.clone());
        let shas = [b"one", b"two", b"six"].map(|bytes| (digest(bytes), bytes));

        projects.limit = 6;

        for (age, (sha, bytes)) in shas.iter().enumerate() {
            projects.store(sha, *bytes).unwrap();

            let time = SystemTime::now() - TOUCH * (10 - age as u32);

            fs::File::options().append(true).open(dir.join(sha)).unwrap().set_modified(time).unwrap();
        }

        projects.load(&shas[0].0).unwrap();
        projects.trim();

        assert!(projects.load(&shas[0].0).is_some());
        assert!(projects.load(&shas[1].0).is_none());
        assert!(projects.load(&shas[2].0).is_some());

        fs::remove_dir_all(dir).unwrap();
    }

    fn earlier(projects: &Projects, sha: &str, work: &Path) {
        let project: Project = serde_json::from_slice(&fs::read(projects.dir.join(sha)).unwrap()).unwrap();

        for file in &project.files {
            let kept = projects.dir.join(&file.sha);
            let bytes = fs::read(&kept).unwrap();

            assert_eq!(digest(&bytes), file.sha);
            File::options().append(true).open(kept).unwrap().set_modified(SystemTime::now()).unwrap();

            let path = work.join(&file.path);

            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }

        let mut files = files(&projects.dir);

        files.sort();
    }

    #[test]
    #[ignore = "measures the time to prepare a project"]
    fn prepare_time() {
        for count in [100, 5000] {
            let dir = private_dir(&std::env::temp_dir()).unwrap();
            let sha = keep(&Projects::new(dir.join("files")), count);
            let bytes: u64 = files(&dir.join("files")).iter().map(|(_, size, _)| size).sum();
            let projects = Projects::new(dir.join("files"));

            println!("{count} files, {bytes} bytes");
            std::thread::sleep(SETTLED * 2);

            for turn in 0..4 {
                let work = dir.join(format!("work-{turn}"));
                fs::create_dir(&work).unwrap();
                let started = std::time::Instant::now();
                projects.prepare(&nowhere(), &sha, &work, &AtomicBool::new(false)).unwrap();
                println!("  now, turn {turn}: {:?}", started.elapsed());
            }

            for turn in 0..4 {
                let work = dir.join(format!("earlier-{turn}"));
                fs::create_dir(&work).unwrap();
                let started = std::time::Instant::now();
                earlier(&projects, &sha, &work);
                println!("  before, turn {turn}: {:?}", started.elapsed());
            }

            fs::remove_dir_all(dir).unwrap();
        }
    }
}
