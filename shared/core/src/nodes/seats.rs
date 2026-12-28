use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use synapse_protocol::Assignment;
use tokio::sync::{watch, Notify};

use super::NO_AGENT;
use crate::limits::Denied;
use crate::state::Cluster;

/// Tickets are never used twice, not even by a cluster that was forgotten and came back.
static TICKETS: AtomicU64 = AtomicU64::new(0);

struct Seat {
    agent_id: String,
    wake: Arc<Notify>,
}

/// The requests of nodes that wait for a task, the oldest first.
#[derive(Default)]
pub(crate) struct Seats {
    waiting: BTreeMap<u64, Seat>,
}

impl Seats {
    fn call(&mut self, ticket: u64) {
        if let Some(seat) = self.waiting.remove(&ticket) {
            seat.wake.notify_one();
        }
    }
}

impl Cluster {
    /// Waits for a task as this agent. The answer is a ticket, and what wakes its holder once.
    pub fn sit(&mut self, agent_id: &str) -> (u64, Arc<Notify>) {
        let wake = Arc::new(Notify::new());
        let ticket = TICKETS.fetch_add(1, Ordering::Relaxed);

        self.seats.waiting.insert(
            ticket,
            Seat {
                agent_id: agent_id.to_string(),
                wake: wake.clone(),
            },
        );

        (ticket, wake)
    }

    /// Ends a wait. When its holder was woken but takes nothing, the next one that can take a task is woken.
    pub fn stand(&mut self, ticket: u64) {
        if self.seats.waiting.remove(&ticket).is_none() {
            self.offer();
        }
    }

    /// Takes a task in place of the wait of this ticket, if there was one.
    pub fn take(&mut self, agent_id: &str, ticket: Option<u64>) -> Option<Assignment> {
        let woken = ticket.is_some_and(|ticket| self.seats.waiting.remove(&ticket).is_none());
        let assignment = self.claim(agent_id);

        if woken && assignment.is_none() {
            self.offer();
        }

        assignment
    }

    /// Wakes one waiting node that can take a task now. Each task that is taken offers the next one.
    pub(crate) fn offer(&mut self) {
        if self.seats.waiting.is_empty() {
            return;
        }

        self.tasks.settle();

        if self.tasks.kinds().next().is_none() {
            return;
        }

        let scene = self.scene();
        let mut idle: HashSet<&str> = HashSet::new();

        let ready = self.seats.waiting.iter().find(|(_, seat)| {
            if idle.contains(seat.agent_id.as_str()) {
                return false;
            }

            let ready = self.next_for(&seat.agent_id, &scene).is_some();

            if !ready {
                idle.insert(&seat.agent_id);
            }

            ready
        });

        if let Some(ticket) = ready.map(|(ticket, _)| *ticket) {
            self.seats.call(ticket);
        }
    }

    /// Wakes every request of an agent, which then learns what happened to it.
    pub(crate) fn dismiss(&mut self, agent_id: &str) {
        let tickets: Vec<u64> =
            self.seats.waiting.iter().filter(|(_, seat)| seat.agent_id == agent_id).map(|(ticket, _)| *ticket).collect();

        for ticket in tickets {
            self.seats.call(ticket);
        }
    }

    /// An agent whose request waits is here, although it sends nothing.
    pub(crate) fn greet_waiting(&mut self) {
        let now = Instant::now();

        for seat in self.seats.waiting.values() {
            if let Some(agent) = self.agents.get_mut(&seat.agent_id) {
                agent.last_seen = now;
            }
        }
    }

    /// Changes each time an attempt of the agent stops counting, and closes when the agent is gone.
    pub fn losses(&self, agent_id: &str) -> Result<watch::Receiver<()>, Denied> {
        self.agents.get(agent_id).map(|agent| agent.lost.subscribe()).ok_or(NO_AGENT)
    }

    pub(crate) fn tell_lost(&self, agent_id: &str) {
        if let Some(agent) = self.agents.get(agent_id) {
            agent.lost.send_replace(());
        }
    }
}
