use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use super::request::Sent;
use super::totals::{Amount, Totals};
use super::Kept;
use crate::accounts::Application;
use crate::artifacts::Module;
use crate::jobs::{Jobs, Readers, Task};
use crate::journal::Journal;
use crate::nodes::{Agent, Seats, Trust};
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
    /// What each node returned of each module.
    pub(crate) trust: HashMap<String, HashMap<String, Trust>>,
    pub(crate) settles: Option<Instant>,
    pub bytes: u64,
    pub(crate) seats: Seats,
    pub readers: Arc<Readers>,
    pub jobs: Jobs,
    pub workflows: Kept<String, Workflow>,
    pub(crate) applications: BTreeMap<String, Application>,
    pub(crate) task_keys: HashMap<Sent, u64>,
    pub(crate) workflow_keys: HashMap<Sent, String>,
    /// The workflows that may go on: a job of theirs ended, or a stage waits for room.
    pub(crate) moving: BTreeSet<String>,
    /// When a client last asked which files it must send.
    pub(crate) asked: Option<Instant>,
    /// How many times unused modules were dropped.
    pub(crate) drops: u64,
    pub(crate) swept: Option<Instant>,
    totals: Arc<Totals>,
    /// What the totals count for this cluster.
    counted: Amount,
    /// The part of it that is still to arrive.
    reserved: Amount,
}

impl Cluster {
    pub(crate) fn new(id: &str, journal: &Journal, totals: &Arc<Totals>) -> Self {
        Self {
            id: id.to_string(),
            journal: journal.clone(),
            totals: totals.clone(),
            ..Self::default()
        }
    }

    pub fn recount(&mut self) {
        self.bytes = self.modules.total() + self.workflows.total() + self.tasks.total() + self.jobs.away_bytes();

        let held = Amount {
            bytes: self.bytes,
            tasks: self.task_count() as u64,
            nodes: self.agents.len() as u64,
        };
        let counted = held + self.reserved;

        self.totals.change(self.counted, counted);
        self.counted = counted;
    }

    /// Remembers what the totals already count and is still to arrive.
    pub(crate) fn reserve(&mut self, extra: Amount) {
        self.reserved = self.reserved + extra;
        self.counted = self.counted + extra;
    }

    /// Ends what was reserved, which arrived or never will, and counts what is here.
    pub(crate) fn settle(&mut self) {
        self.reserved = Amount::default();
        self.recount();
    }

    pub(crate) fn settling(&self) -> bool {
        self.settles.is_some_and(|settles| Instant::now() < settles)
    }

    pub(crate) fn empty(&self) -> bool {
        self.task_count() == 0
            && self.agents.is_empty()
            && self.modules.is_empty()
            && self.workflows.is_empty()
            && self.applications.is_empty()
    }
}
