use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use bytes::Bytes;

use crate::jobs::{file_size, RUNNING};
use crate::journal::Change;
use crate::limits::Denied;
use crate::state::{idle, Cluster, Store, Weighed, ITEM_BYTES};

/// A WebAssembly module, a file of a project or the list of the files of a project, by its digest.
pub(crate) struct Module {
    pub(crate) bytes: Bytes,
    pub(crate) used: SystemTime,
    pub(crate) files: OnceLock<Option<HashSet<String>>>,
}

impl Weighed for Module {
    fn weight(&self) -> u64 {
        ITEM_BYTES + self.bytes.len() as u64
    }
}

impl Cluster {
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

    pub fn module(&self, sha: &str, key: Option<&str>) -> Option<Bytes> {
        let allowed = key.is_none_or(|key| {
            self.tasks.of(RUNNING).any(|(_, task)| {
                let named = match &task.spec.command {
                    Some(_) => task.spec.project.as_deref() == Some(sha),
                    None => task.spec.module_sha == sha,
                };

                named && self.leased_to(task, key)
            })
        });

        self.modules.get(sha).filter(|_| allowed).map(|module| module.bytes.clone())
    }

    /// Drops the unused modules and files that were last used together, longest ago.
    pub(crate) fn drop_unused_module(&mut self, age: Duration) -> bool {
        let used: HashSet<&str> = self
            .tasks
            .values()
            .filter(|task| !task.finished() || task.quarantined)
            .map(|task| task.spec.module_sha.as_str())
            .chain(self.needed_files())
            .collect();

        let unused: Vec<(&String, SystemTime)> = self
            .modules
            .iter()
            .filter(|(sha, module)| !used.contains(sha.as_str()) && idle(module.used) >= age)
            .map(|(sha, module)| (sha, module.used))
            .collect();

        let Some(oldest) = unused.iter().map(|(_, used)| *used).min() else {
            return false;
        };

        let gone: HashSet<String> = unused.into_iter().filter(|(_, used)| *used == oldest).map(|(sha, _)| sha.clone()).collect();

        self.modules.retain(|sha, _| !gone.contains(sha));
        self.trust.retain(|(_, module), _| !gone.contains(module));
        self.recount();

        for sha in gone {
            self.journal.record(|| Change::DropModule {
                cluster: self.id.clone(),
                sha,
            });
        }

        true
    }
}

impl Store {
    pub fn put_module(&mut self, id: &str, sha: &str, bytes: Bytes) -> Result<(), Denied> {
        if self.get_mut(id).is_some_and(|cluster| cluster.use_module(sha)) {
            return Ok(());
        }

        self.make_room(id, file_size("", &bytes))?;

        let cluster = self.open(id);
        let used = SystemTime::now();

        cluster.journal.record(|| Change::Module {
            cluster: id.to_string(),
            sha: sha.to_string(),
            bytes: bytes.clone(),
            used,
        });

        cluster.modules.insert(sha.to_string(), Module::new(bytes, used));
        cluster.recount();

        Ok(())
    }
}
