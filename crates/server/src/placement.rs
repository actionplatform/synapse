use std::collections::HashMap;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use synapse_protocol::{NewTask, RegisterRequest, NODE_PREFIX, ON_BATTERY};

use crate::limits::Denied;
use crate::usage::Meter;

/// How long a task waits for a node with free resources before it goes to one that only has them on paper.
pub const PATIENCE: Duration = Duration::from_secs(30);
pub const ONLINE: Duration = Duration::from_secs(15);

pub const NO_NODE: Denied = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "no node of this cluster accepts this task: check its labels, the taints of the nodes and whether they run commands",
);
pub const NO_PAIR: Denied = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "no two nodes of this cluster can run this task, and validation compares the results of two",
);
pub const NO_MEMORY: Denied = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "no node of this cluster has the memory this task asks for",
);
pub const NO_CPU: Denied = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "no node of this cluster has the CPUs this task asks for together with its memory",
);

/// What the tasks a node is running have reserved.
#[derive(Clone, Copy, Default)]
pub struct Load {
    memory_mb: u64,
    cpu_millis: u64,
    tasks: usize,
}

impl Load {
    pub fn add(&mut self, spec: &NewTask) {
        self.memory_mb = self.memory_mb.saturating_add(spec.limits.memory_mb);
        self.cpu_millis = self.cpu_millis.saturating_add(spec.cpu_millis);
        self.tasks += 1;
    }
}

pub struct Agent {
    pub request: RegisterRequest,
    pub last_seen: Instant,
    pub completed: u64,
    pub key: String,
    pub meter: Meter,
    /// Takes no new task, and finishes the ones it has.
    pub drained: bool,
    /// Takes no task until a rule of its owner allows it, and may be silent for long.
    pub paused: bool,
}

impl Agent {
    fn has(&self, label: &str) -> bool {
        self.request.labels.iter().any(|known| known == label) || label.strip_prefix(NODE_PREFIX) == Some(&self.request.name)
    }

    /// Whether the node may ever run the task, whatever its machine is doing now.
    pub fn accepts(&self, spec: &NewTask) -> bool {
        let mut taints = self.request.taints.iter().filter(|taint| *taint != ON_BATTERY);

        (self.request.shell || spec.command.is_none())
            && spec.runs_on.iter().all(|label| self.has(label))
            && !spec.avoid.iter().any(|label| self.has(label))
            && taints.all(|taint| spec.tolerates.contains(taint))
    }

    /// Whether the task can start now on the power the machine has.
    pub fn powered(&self, spec: &NewTask) -> bool {
        let named = |list: &[String]| list.iter().any(|name| name == ON_BATTERY);
        let refused = named(&self.request.taints) && !named(&spec.tolerates);

        self.request.on_battery != Some(true) || !(refused || named(&spec.avoid))
    }

    pub fn has_memory(&self, spec: &NewTask, load: Load) -> bool {
        load.memory_mb.saturating_add(spec.limits.memory_mb) <= self.request.memory_mb
    }

    fn has_cpu(&self, spec: &NewTask, load: Load) -> bool {
        load.cpu_millis.saturating_add(spec.cpu_millis) <= self.cpu_millis()
    }

    pub fn lacks(&self, spec: &NewTask, load: Load) -> Vec<String> {
        let mut lacks = Vec::new();

        if self.paused {
            lacks.push("an end of its pause: the node is paused".to_string());
        } else if self.last_seen.elapsed() > ONLINE {
            lacks.push("a connection: the node is offline".to_string());
        }

        if self.drained {
            lacks.push("a resume: the node is drained".to_string());
        }

        if spec.command.is_some() && !self.request.shell {
            lacks.push("support for shell commands".to_string());
        }

        for label in spec.runs_on.iter().filter(|label| !self.request.labels.contains(label)) {
            lacks.push(format!("the label {label}"));
        }

        if !self.has_memory(spec, load) {
            let free = self.request.memory_mb.saturating_sub(load.memory_mb);

            lacks.push(format!("memory: {} MB asked, {free} MB not reserved", spec.limits.memory_mb));
        }

        if !self.has_cpu(spec, load) {
            let free = self.cpu_millis().saturating_sub(load.cpu_millis);

            lacks.push(format!("CPU: {} asked, {} not reserved", spec.cpu_millis as f64 / 1000.0, free as f64 / 1000.0));
        }

        if load.tasks >= self.slots() {
            lacks.push("a free task slot".to_string());
        }

        lacks
    }

    pub fn holds(&self, spec: &NewTask, load: Load) -> bool {
        self.has_memory(spec, load) && self.has_cpu(spec, load)
    }

    fn cpu_millis(&self) -> u64 {
        self.request.cpus as u64 * 1000
    }

    /// Whether the last report of the machine shows the resources as free. A node that reports nothing is trusted.
    fn relaxed(&self, spec: &NewTask) -> bool {
        let Some(usage) = self.meter.last(Instant::now()) else {
            return true;
        };

        let free_mb = usage.memory_total_mb.saturating_sub(usage.memory_used_mb);
        let idle = self.cpu_millis() as f64 * f64::from(100.0 - usage.cpu_percent) / 100.0;

        spec.limits.memory_mb <= free_mb && spec.cpu_millis as f64 <= idle
    }

    fn slots(&self) -> usize {
        self.meter.last(Instant::now()).map_or(1, |usage| usage.slots.max(1))
    }

    fn has_slot(&self, load: Load) -> bool {
        !self.paused && self.last_seen.elapsed() <= ONLINE && load.tasks < self.slots()
    }
}

/// Whether a node that holds the task should leave it to another one, whose machine has more room right now.
pub fn yields(agents: &HashMap<String, Agent>, loads: &HashMap<String, Load>, id: &str, spec: &NewTask, waited: Duration) -> bool {
    if waited >= PATIENCE || agents[id].relaxed(spec) {
        return false;
    }

    agents.iter().filter(|(other, _)| *other != id).any(|(other, agent)| {
        let load = loads.get(other).copied().unwrap_or_default();

        !agent.drained && agent.accepts(spec) && agent.powered(spec) && agent.holds(spec, load) && agent.has_slot(load) && agent.relaxed(spec)
    })
}
