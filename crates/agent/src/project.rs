use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use anyhow::{bail, ensure, Result};
use sha2::{Digest, Sha256};
use synapse_protocol::project::{Project, ProjectFile, BATCH_BYTES};
use synapse_protocol::Client;

const CACHE_BYTES: u64 = 2 << 30;

/// The files of projects on this machine, by digest, so the next task downloads only what changed.
pub struct Projects {
    dir: PathBuf,
    limit: u64,
    names: AtomicU64,
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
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

/// Splits the files in groups that fit in one answer. A larger file goes alone.
fn batches<'a>(files: &[&'a ProjectFile]) -> Vec<Vec<&'a ProjectFile>> {
    let mut batches: Vec<Vec<&ProjectFile>> = Vec::new();
    let mut size = 0;

    for file in files {
        match batches.last_mut() {
            Some(batch) if size + file.size <= BATCH_BYTES => batch.push(file),
            _ => {
                batches.push(vec![file]);
                size = 0;
            }
        }

        size += file.size;
    }

    batches
}

impl Projects {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            limit: CACHE_BYTES,
            names: AtomicU64::new(0),
        }
    }

    fn load(&self, sha: &str) -> Option<Vec<u8>> {
        let path = self.dir.join(sha);
        let bytes = fs::read(&path).ok().filter(|bytes| digest(bytes) == sha)?;

        if let Ok(file) = fs::File::options().append(true).open(path) {
            let _ = file.set_modified(SystemTime::now());
        }

        Some(bytes)
    }

    fn store(&self, sha: &str, bytes: &[u8]) -> io::Result<()> {
        let part = self.dir.join(format!("part-{}", self.names.fetch_add(1, Ordering::Relaxed)));

        fs::create_dir_all(&self.dir)?;
        fs::write(&part, bytes)?;
        fs::rename(part, self.dir.join(sha))
    }

    /// The bytes of a file of a project, from this machine or from the server.
    pub fn read(&self, client: &Client, project: &str, file: &ProjectFile) -> Result<Vec<u8>> {
        if let Some(bytes) = self.load(&file.sha) {
            return Ok(bytes);
        }

        let Some(bytes) = client.read_files(project, std::slice::from_ref(&file.sha))?.pop() else {
            bail!("the server did not send {:?}", file.path);
        };

        self.store(&file.sha, &bytes)?;

        Ok(bytes)
    }

    /// Rebuilds the folder of a project in `work`, which is empty.
    pub fn prepare(&self, client: &Client, sha: &str, work: &Path, lost: &AtomicBool) -> Result<Project> {
        let project: Project = serde_json::from_slice(&client.get_module(sha)?)?;

        project.check()?;

        let mut seen = HashSet::new();
        let missing: Vec<&ProjectFile> =
            project.files.iter().filter(|file| seen.insert(file.sha.as_str()) && !self.dir.join(&file.sha).is_file()).collect();

        for batch in batches(&missing) {
            ensure!(!lost.load(Ordering::Relaxed), "the server took the task back");

            let shas: Vec<String> = batch.iter().map(|file| file.sha.clone()).collect();

            for (sha, bytes) in shas.iter().zip(client.read_files(sha, &shas)?) {
                self.store(sha, &bytes)?;
            }
        }

        for file in &project.files {
            ensure!(!lost.load(Ordering::Relaxed), "the server took the task back");

            let path = work.join(&file.path);
            let bytes = self.read(client, sha, file)?;

            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }

            fs::write(&path, bytes)?;

            if file.executable {
                set_executable(&path)?;
            }
        }

        self.trim();

        Ok(project)
    }

    /// Deletes the files used longest ago until the rest fits.
    fn trim(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };

        let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;

                Some((metadata.modified().ok()?, metadata.len(), entry.path()))
            })
            .collect();

        let mut size: u64 = files.iter().map(|(_, size, _)| size).sum();

        files.sort();

        for (_, bytes, path) in files {
            if size <= self.limit {
                return;
            }

            if fs::remove_file(path).is_ok() {
                size -= bytes;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::files::private_dir;

    fn file(size: u64) -> ProjectFile {
        ProjectFile {
            size,
            ..ProjectFile::default()
        }
    }

    #[test]
    fn a_batch_stays_small_and_a_large_file_goes_alone() {
        let files = [file(1), file(2), file(BATCH_BYTES * 2), file(3), file(BATCH_BYTES), file(1)];
        let sizes: Vec<Vec<u64>> =
            batches(&files.iter().collect::<Vec<_>>()).iter().map(|batch| batch.iter().map(|file| file.size).collect()).collect();

        assert_eq!(sizes, [vec![1, 2], vec![BATCH_BYTES * 2], vec![3], vec![BATCH_BYTES], vec![1]]);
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

            let time = SystemTime::now() - Duration::from_secs(100 - age as u64);

            fs::File::options().append(true).open(dir.join(sha)).unwrap().set_modified(time).unwrap();
        }

        projects.load(&shas[0].0).unwrap();
        projects.trim();

        assert!(projects.load(&shas[0].0).is_some());
        assert!(projects.load(&shas[1].0).is_none());
        assert!(projects.load(&shas[2].0).is_some());

        fs::remove_dir_all(dir).unwrap();
    }
}
