use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::Notify;

use super::ITEM_BYTES;
use crate::accounts::Application;
use crate::artifacts::Module;
use crate::jobs::{Jobs, Readers, Task};
use crate::journal::Journal;
use crate::nodes::{Agent, Trust};
use crate::workflows::Workflow;

/// Everything the server knows about one cluster. Each feature adds its own rules to it.
#[derive(Default)]
pub struct Cluster {
    pub id: String,
    pub journal: Journal,
    pub(crate) next_task: u64,
    pub(crate) next_agent: u64,
    pub tasks: BTreeMap<u64, Task>,
    pub agents: HashMap<String, Agent>,
    pub(crate) replaced: VecDeque<String>,
    pub(crate) modules: HashMap<String, Module>,
    pub(crate) trust: HashMap<(String, String), Trust>,
    pub(crate) settles: Option<Instant>,
    pub bytes: u64,
    pub notify: Arc<Notify>,
    pub readers: Arc<Readers>,
    pub jobs: Jobs,
    pub workflows: HashMap<String, Workflow>,
    pub(crate) applications: BTreeMap<String, Application>,
}

impl Cluster {
    pub(crate) fn new(id: &str, journal: &Journal) -> Self {
        Self {
            id: id.to_string(),
            journal: journal.clone(),
            ..Self::default()
        }
    }

    pub fn recount(&mut self) {
        let modules: u64 = self.modules.values().map(|module| ITEM_BYTES + module.bytes.len() as u64).sum();

        let workflows: u64 = self.workflows.values().map(|workflow| ITEM_BYTES + workflow.size()).sum();

        self.bytes = modules + workflows + self.tasks.values().map(Task::size).sum::<u64>();
    }

    pub(crate) fn settling(&self) -> bool {
        self.settles.is_some_and(|settles| Instant::now() < settles)
    }

    pub(crate) fn empty(&self) -> bool {
        self.tasks.is_empty()
            && self.agents.is_empty()
            && self.modules.is_empty()
            && self.workflows.is_empty()
            && self.applications.is_empty()
    }
}
