use std::collections::HashSet;

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};

use crate::identity::safe_name;
use crate::NewTask;

/// What an agent must have to receive a project folder and to send files back.
pub const FILES_FEATURE: &str = "files";
/// What an agent must have to keep a cache between tasks.
pub const CACHE_FEATURE: &str = "cache";
const MAX_CACHE_NAME: usize = 64;
pub const MAX_PROJECT_FILES: usize = 10_000;
pub const MAX_PATH: usize = 255;
pub const MAX_PATTERNS: usize = 64;
/// How much an agent asks for at once. The server always answers this much.
pub const BATCH_BYTES: u64 = 16 << 20;
/// The output with the changes a command made to its project.
pub const PATCH_NAME: &str = "changes.patch";
const LENGTH: usize = size_of::<u64>();

/// One exact version of a folder. The files themselves are kept by their digest.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Project {
    pub files: Vec<ProjectFile>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct ProjectFile {
    pub path: String,
    pub sha: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub executable: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Digests {
    pub shas: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Missing {
    pub missing: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ProjectResponse {
    pub project: String,
}

/// Whether the path stays inside the folder it is joined to, on every system.
pub fn safe_path(path: &str) -> bool {
    path.len() <= MAX_PATH && !path.contains('\0') && path.split('/').all(safe_name)
}

fn digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether the text names a cache. It becomes the name of a folder on every system.
pub fn valid_cache(name: &str) -> bool {
    name.len() <= MAX_CACHE_NAME
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.ends_with(|c: char| c.is_ascii_alphanumeric())
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

impl Project {
    pub fn check(&self) -> Result<()> {
        ensure!(!self.files.is_empty(), "the project has no files");
        ensure!(self.files.len() <= MAX_PROJECT_FILES, "a project can have at most {MAX_PROJECT_FILES} files");

        let mut paths = HashSet::new();
        let mut folders = HashSet::new();

        for file in &self.files {
            let path = file.path.as_str();

            ensure!(safe_path(path), "bad path {path:?}");
            ensure!(!path.split('/').any(|part| part.eq_ignore_ascii_case(".git")), "{path:?} belongs to Git");
            ensure!(digest(&file.sha), "bad digest of {path:?}");
            ensure!(paths.insert(path), "{path:?} appears twice");

            folders.extend(path.match_indices('/').map(|(end, _)| &path[..end]));
        }

        if let Some(path) = paths.intersection(&folders).next() {
            bail!("{path:?} is a file and a folder");
        }

        Ok(())
    }
}

impl NewTask {
    /// The features an agent must have to run the task.
    pub fn features(&self) -> Vec<&'static str> {
        let files = self.project.is_some() || !self.artifacts.is_empty() || self.patch;

        files.then_some(FILES_FEATURE).into_iter().chain(self.cache.as_ref().map(|_| CACHE_FEATURE)).collect()
    }

    pub fn check_files(&self) -> Result<()> {
        if self.features().is_empty() {
            return Ok(());
        }

        ensure!(self.command.is_some(), "only a command takes a project, artifacts, a patch or a cache");
        ensure!(!self.patch || self.project.is_some(), "a patch needs a project");
        ensure!(self.artifacts.len() <= MAX_PATTERNS, "a task can have at most {MAX_PATTERNS} patterns of artifacts");

        if let Some(name) = &self.cache {
            ensure!(
                valid_cache(name),
                "bad cache name {name:?}: use letters, digits, '-', '_' and '.', at most {MAX_CACHE_NAME}"
            );
        }

        for pattern in &self.artifacts {
            ensure!(safe_path(pattern), "bad pattern {pattern:?}: use a path inside the folder, with /");
        }

        Ok(())
    }
}

/// Joins files in one body, each after its length in eight bytes, big endian.
pub fn pack<T: AsRef<[u8]>>(files: &[T]) -> Vec<u8> {
    let size = files.iter().map(|file| LENGTH + file.as_ref().len()).sum();
    let mut body = Vec::with_capacity(size);

    for file in files {
        body.extend_from_slice(&(file.as_ref().len() as u64).to_be_bytes());
        body.extend_from_slice(file.as_ref());
    }

    body
}

/// The files of a body made by `pack`.
pub fn unpack(mut body: &[u8]) -> Result<Vec<&[u8]>> {
    let mut files = Vec::new();

    while !body.is_empty() {
        let Some((length, rest)) = body.split_first_chunk::<LENGTH>() else {
            bail!("the files end too early");
        };

        let length = usize::try_from(u64::from_be_bytes(*length))?;

        ensure!(length <= rest.len(), "the files end too early");

        let (file, rest) = rest.split_at(length);

        files.push(file);
        body = rest;
    }

    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(paths: &[&str]) -> Project {
        let files = paths.iter().map(|path| ProjectFile {
            path: path.to_string(),
            sha: "0".repeat(64),
            ..ProjectFile::default()
        });

        Project {
            files: files.collect(),
        }
    }

    #[test]
    fn a_path_stays_inside_the_project() {
        assert!(project(&["src/main.rs", ".github/a b.yml", "src/lib.rs"]).check().is_ok());

        for path in
            ["", "/etc/passwd", "../x", "a/../../x", "a//b", "a/", "./a", "C:/x", "a\\..\\x", "a\0b", ".git/config", "x/.GIT/y"]
        {
            assert!(project(&[path]).check().is_err(), "{path:?}");
        }

        assert!(project(&["a", "a"]).check().is_err());
        assert!(project(&["a", "a/b"]).check().is_err());
        assert!(project(&[]).check().is_err());
    }

    #[test]
    fn packed_files_come_back_and_a_cut_body_is_refused() {
        let files: [&[u8]; 3] = [b"one", b"", b"three"];
        let body = pack(&files);

        assert_eq!(unpack(&body).unwrap(), files);
        assert!(unpack(&body[..body.len() - 1]).is_err());
        assert!(unpack(&body[..4]).is_err());
        assert!(unpack(&u64::MAX.to_be_bytes()).is_err());
    }

    #[test]
    fn only_a_command_takes_files() {
        let command = NewTask {
            command: Some("true".into()),
            artifacts: vec!["dist/**/*.whl".into()],
            ..NewTask::default()
        };

        assert!(command.check_files().is_ok());
        assert_eq!(command.features(), [FILES_FEATURE]);

        let module = NewTask {
            command: None,
            ..command.clone()
        };
        let outside = NewTask {
            artifacts: vec!["../*".into()],
            ..command.clone()
        };
        let alone = NewTask {
            patch: true,
            ..command
        };

        for task in [module, outside, alone] {
            assert!(task.check_files().is_err());
        }

        assert!(NewTask::default().features().is_empty());
    }

    #[test]
    fn a_cache_has_the_name_of_a_folder() {
        for name in ["cargo", "cargo-1.90", "Web_2"] {
            assert!(valid_cache(name), "{name}");
        }

        for name in ["", ".", "..", ".git", "a/b", "a\\b", "a b", "c:", "end.", &"x".repeat(65)] {
            assert!(!valid_cache(name), "{name}");
        }

        let task = NewTask {
            command: Some("true".into()),
            cache: Some("cargo".into()),
            ..NewTask::default()
        };

        assert!(task.check_files().is_ok());
        assert_eq!(task.features(), [CACHE_FEATURE]);

        let module = NewTask {
            command: None,
            ..task
        };

        assert!(module.check_files().is_err());
    }
}
