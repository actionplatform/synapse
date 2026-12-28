use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;

use super::Content;
use crate::jobs::{file_size, Task, PENDING, RUNNING, SET_ASIDE, STAGING};
use crate::journal::Change;
use crate::limits::Denied;
use crate::state::{idle, Cluster, Store, Weighed, ITEM_BYTES};

/// A WebAssembly module, a file of a project or the list of the files of a project, by its digest.
pub(crate) struct Module {
    pub(crate) content: Content,
    pub(crate) used: SystemTime,
    pub(crate) files: OnceLock<Option<Arc<HashSet<String>>>>,
    /// When all the files of the project were last found and marked, and how many drops of modules there were by then.
    pub(crate) checked: Option<(Instant, u64)>,
}

impl Weighed for Module {
    type Moment = SystemTime;
    type Kind = ();

    fn weight(&self) -> u64 {
        ITEM_BYTES + self.content.size()
    }

    fn aging(&self) -> Option<(usize, SystemTime)> {
        Some((0, self.used))
    }
}

impl Cluster {
    /// The tasks whose modules and files must stay: the open ones, and those in quarantine.
    pub(crate) fn needing(&self) -> impl Iterator<Item = &Task> {
        [STAGING, PENDING, RUNNING, SET_ASIDE].into_iter().flat_map(move |group| self.tasks.of(group)).map(|(_, task)| task)
    }

    pub(crate) fn use_module(&mut self, sha: &str) -> bool {
        let Some(module) = self.modules.get_mut(sha) else {
            return false;
        };

        let used = SystemTime::now();
        module.used = used;

        self.journal.record(|| Change::UseModule {
            cluster: self.id.clone(),
            sha: sha.to_string(),
            used,
        });

        true
    }

    pub fn module(&self, sha: &str, key: Option<&str>) -> Option<Content> {
        let allowed = key.is_none_or(|key| {
            self.tasks.of(RUNNING).any(|(_, task)| {
                let named = match &task.spec.command {
                    Some(_) => task.spec.project.as_deref() == Some(sha),
                    None => task.spec.module_sha == sha,
                };

                named && self.leased_to(task, key)
            })
        });

        self.modules.get(sha).filter(|_| allowed).map(|module| module.content.clone())
    }

    /// Keeps the bytes of a module that only the database held.
    pub fn warm(&mut self, sha: &str, bytes: &Bytes) {
        if let Some(module) = self.modules.get_mut(sha) {
            module.content = bytes.clone().into();
        }
    }

    /// Drops the unused modules and files that were last used together, longest ago.
    pub(crate) fn drop_unused_module(&mut self, age: Duration) -> bool {
        self.modules.settle();

        let mut old = self.modules.oldest(0).take_while(|(used, _)| idle(*used) >= age).peekable();

        if old.peek().is_none() {
            return false;
        }

        let needed: HashSet<&str> = self.needing().map(|task| task.spec.module_sha.as_str()).chain(self.needed_files()).collect();

        let mut unused = old.filter(|(_, sha)| !needed.contains(sha.as_str())).peekable();

        let Some(oldest) = unused.peek().map(|(used, _)| *used) else {
            return false;
        };

        let gone: HashSet<String> = unused.take_while(|(used, _)| *used == oldest).map(|(_, sha)| sha.clone()).collect();

        self.drop_modules(gone);

        true
    }

    pub(crate) fn drop_modules(&mut self, gone: HashSet<String>) {
        for sha in &gone {
            self.modules.remove(sha);
        }

        for modules in self.trust.values_mut() {
            modules.retain(|module, _| !gone.contains(module));
        }

        self.trust.retain(|_, modules| !modules.is_empty());
        self.drops += 1;
        self.recount();

        for sha in gone {
            self.journal.record(|| Change::DropModule {
                cluster: self.id.clone(),
                sha,
            });
        }
    }
}

impl Store {
    pub fn put_module(&mut self, id: &str, sha: &str, bytes: Bytes) -> Result<(), Denied> {
        if self.get_mut(id).is_some_and(|cluster| cluster.use_module(sha)) {
            return Ok(());
        }

        self.make_room(id, file_size("", bytes.len() as u64))?;

        let cluster = self.open(id);
        let used = SystemTime::now();

        cluster.journal.record(|| Change::Module {
            cluster: id.to_string(),
            sha: sha.to_string(),
            bytes: bytes.clone(),
            used,
        });

        cluster.modules.insert(sha.to_string(), Module::new(bytes, used));
        cluster.settle();

        Ok(())
    }
}
