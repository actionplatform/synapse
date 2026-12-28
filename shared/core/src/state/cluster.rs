use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::Notify;

use super::Kept;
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
    pub tasks: Kept<u64, Task>,
    pub agents: HashMap<String, Agent>,
    pub(crate) replaced: VecDeque<String>,
    pub(crate) modules: Kept<String, Module>,
    pub(crate) trust: HashMap<(String, String), Trust>,
    pub(crate) settles: Option<Instant>,
    pub bytes: u64,
    pub notify: Arc<Notify>,
    pub readers: Arc<Readers>,
    pub jobs: Jobs,
    pub workflows: Kept<String, Workflow>,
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
        self.bytes = self.modules.total() + self.workflows.total() + self.tasks.total();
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
