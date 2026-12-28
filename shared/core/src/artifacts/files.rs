use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use http::StatusCode;
use synapse_protocol::project::Project;

use super::modules::Module;
use super::Content;
use crate::jobs::{file_size, RUNNING};
use crate::journal::Change;
use crate::limits::Denied;
use crate::state::{idle, Cluster, Store};
use crate::workflows::OPEN;

const FRESH: Duration = Duration::from_secs(60);
const NO_PROJECT: Denied =
    (StatusCode::UNPROCESSABLE_ENTITY, "the project was not uploaded, or the server no longer holds it: send it again");
const INCOMPLETE: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "a file of the project was not uploaded");

impl Module {
    pub(crate) fn new(content: impl Into<Content>, used: SystemTime) -> Self {
        Self {
            content: content.into(),
            used,
            files: OnceLock::new(),
            checked: None,
        }
    }

    /// The digests a project names, or nothing when this is not a project.
    fn files(&self) -> Option<&Arc<HashSet<String>>> {
        if self.files.get().is_none() {
            self.content.here()?;
        }

        let read = || {
            let project: Project = serde_json::from_slice(self.content.here()?).ok()?;

            project.check().ok()?;

            Some(Arc::new(project.files.into_iter().map(|file| file.sha).collect()))
        };

        self.files.get_or_init(read).as_ref()
    }
}

impl Cluster {
    /// Marks files as used now. A recent mark is kept, so a large project does not write one row for each file every time.
    fn use_files<'a>(&mut self, shas: impl Iterator<Item = &'a String>) {
        let now = SystemTime::now();

        for sha in shas {
            if self.modules.get(sha).is_none_or(|module| idle(module.used) < FRESH) {
                continue;
            }

            let Some(module) = self.modules.get_mut(sha) else {
                continue;
            };

            module.used = now;

            self.journal.record(|| Change::UseModule {
                cluster: self.id.clone(),
                sha: sha.clone(),
                used: now,
            });
        }
    }

    /// Marks a project and its files as used. False when one of them is not here.
    fn use_project(&mut self, sha: &str) -> bool {
        let Some(module) = self.modules.get(sha) else {
            return false;
        };

        if module.checked.is_some_and(|(at, drops)| at.elapsed() < FRESH && drops == self.drops) {
            return true;
        }

        let Some(files) = module.files().cloned() else {
            return false;
        };

        if !files.iter().all(|file| self.modules.contains_key(file)) {
            return false;
        }

        self.use_files(files.iter().chain([&sha.to_string()]));

        if let Some(module) = self.modules.get_mut(sha) {
            module.checked = Some((Instant::now(), self.drops));
        }

        true
    }

    /// The projects that open work needs.
    pub(crate) fn needed_projects(&self) -> HashSet<&str> {
        let tasks = self.needing().map(|task| &task.spec.project);

        let stages = self.workflows.of(OPEN).flat_map(|(_, workflow)| workflow.spec.stages.iter().map(|stage| &stage.project));

        tasks.chain(stages).flatten().map(String::as_str).collect()
    }

    /// The projects that open work needs, with their files.
    pub(crate) fn needed_files(&self) -> HashSet<&str> {
        let projects = self.needed_projects();

        let files: HashSet<&str> = projects
            .iter()
            .filter_map(|project| self.modules.get(*project).and_then(Module::files))
            .flat_map(|files| files.iter().map(String::as_str))
            .collect();

        projects.union(&files).copied().collect()
    }

    /// Reads files of a project. An agent reads only those of the task it runs.
    pub fn project_files(&self, project: &str, key: Option<&str>, shas: &[String]) -> Option<Vec<Content>> {
        let allowed = key.is_none_or(|key| {
            self.tasks.of(RUNNING).any(|(_, task)| task.spec.project.as_deref() == Some(project) && self.leased_to(task, key))
        });

        let files = self.modules.get(project).filter(|_| allowed)?.files()?;

        shas.iter()
            .map(|sha| self.modules.get(sha).filter(|_| files.contains(sha)).map(|module| module.content.clone()))
            .collect()
    }
}

impl Store {
    pub fn missing_files(&mut self, id: &str, shas: Vec<String>) -> Vec<String> {
        let Some(cluster) = self.get_mut(id) else {
            return shas;
        };

        cluster.asked = Some(Instant::now());
        cluster.use_files(shas.iter());

        shas.into_iter().filter(|sha| !cluster.modules.contains_key(sha)).collect()
    }

    pub fn put_files(&mut self, id: &str, files: Vec<(String, Bytes)>) -> Result<(), Denied> {
        let mut seen = HashSet::new();

        let new: Vec<_> = files
            .into_iter()
            .filter(|(sha, _)| !self.get(id).is_some_and(|cluster| cluster.modules.contains_key(sha)))
            .filter(|(sha, _)| seen.insert(sha.clone()))
            .collect();

        if new.is_empty() {
            return Ok(());
        }

        self.make_room(id, new.iter().map(|(_, bytes)| file_size("", bytes.len() as u64)).sum())?;

        let cluster = self.open(id);
        let used = SystemTime::now();

        for (sha, bytes) in new {
            cluster.journal.record(|| Change::Module {
                cluster: id.to_string(),
                sha: sha.clone(),
                bytes: bytes.clone(),
                used,
            });

            cluster.modules.insert(sha, Module::new(bytes, used));
        }

        cluster.settle();

        Ok(())
    }

    pub fn put_project(&mut self, id: &str, sha: &str, body: Bytes, project: &Project) -> Result<(), Denied> {
        let complete = |cluster: &Cluster| project.files.iter().all(|file| cluster.modules.contains_key(&file.sha));

        if !self.get(id).is_some_and(complete) {
            return Err(INCOMPLETE);
        }

        self.put_files(id, vec![(sha.to_string(), body.clone())])?;

        if let Some(module) = self.get_mut(id).and_then(|cluster| cluster.modules.get_mut(sha)) {
            module.content = body.into();
            module.files.get_or_init(|| Some(Arc::new(project.files.iter().map(|file| file.sha.clone()).collect())));
        }

        self.require_project(id, sha)
    }

    /// Refuses a project that is not here with all its files, and marks one that is.
    pub fn require_project(&mut self, id: &str, sha: &str) -> Result<(), Denied> {
        if self.get_mut(id).is_some_and(|cluster| cluster.use_project(sha)) {
            return Ok(());
        }

        Err(NO_PROJECT)
    }
}
