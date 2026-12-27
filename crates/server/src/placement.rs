use std::collections::HashMap;
use std::fmt;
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
pub const NO_MEMORY: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "no node of this cluster has the memory this task asks for");
pub const NO_CPU: Denied =
    (StatusCode::UNPROCESSABLE_ENTITY, "no node of this cluster has the CPUs this task asks for together with its memory");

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

/// Why a node never runs a task.
enum Refusal<'a> {
    Shell,
    Label(&'a str),
    Avoided(&'a str),
    Taint(&'a str),
}

impl fmt::Display for Refusal<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shell => write!(f, "support for shell commands"),
            Self::Label(label) => write!(f, "the label {label}"),
            Self::Avoided(label) => write!(f, "a task that does not avoid {label}"),
            Self::Taint(taint) => write!(f, "a task that tolerates {taint}"),
        }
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

    fn refusals<'a>(&'a self, spec: &'a NewTask) -> impl Iterator<Item = Refusal<'a>> {
        let shell = (spec.command.is_some() && !self.request.shell).then_some(Refusal::Shell);
        let labels = spec.runs_on.iter().filter(|label| !self.has(label));
        let avoided = spec.avoid.iter().filter(|label| self.has(label));
        let taints = self.request.taints.iter().filter(|taint| *taint != ON_BATTERY && !spec.tolerates.contains(taint));

        shell
            .into_iter()
            .chain(labels.map(|label| Refusal::Label(label)))
            .chain(avoided.map(|label| Refusal::Avoided(label)))
            .chain(taints.map(|taint| Refusal::Taint(taint)))
    }

    /// Whether the node may ever run the task, whatever its machine is doing now.
    pub fn accepts(&self, spec: &NewTask) -> bool {
        self.refusals(spec).next().is_none()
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

        lacks.extend(self.refusals(spec).map(|refusal| refusal.to_string()));

        if !self.powered(spec) {
            lacks.push("a power supply: the node runs on its battery".to_string());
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
pub fn yields(
    agents: &HashMap<String, Agent>,
    loads: &HashMap<String, Load>,
    id: &str,
    spec: &NewTask,
    waited: Duration,
) -> bool {
    if waited >= PATIENCE || agents[id].relaxed(spec) {
        return false;
    }

    agents.iter().filter(|(other, _)| *other != id).any(|(other, agent)| {
        let load = loads.get(other).copied().unwrap_or_default();

        !agent.drained
            && agent.accepts(spec)
            && agent.powered(spec)
            && agent.holds(spec, load)
            && agent.has_slot(load)
            && agent.relaxed(spec)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(request: RegisterRequest) -> Agent {
        Agent {
            request,
            last_seen: Instant::now(),
            completed: 0,
            key: "key".into(),
            meter: Meter::default(),
            drained: false,
            paused: false,
        }
    }

    #[test]
    fn a_node_lacks_nothing_only_when_it_takes_the_task() {
        let texts = |list: &[&str]| -> Vec<String> { list.iter().map(|text| text.to_string()).collect() };
        let node = agent(RegisterRequest {
            name: "old".into(),
            cpus: 1,
            memory_mb: 1024,
            labels: texts(&["linux"]),
            taints: texts(&["gpu", ON_BATTERY]),
            on_battery: Some(true),
            ..RegisterRequest::default()
        });
        let fitting = NewTask {
            runs_on: texts(&["linux", "node:old"]),
            tolerates: texts(&["gpu", ON_BATTERY]),
            ..NewTask::default()
        };
        let lacks = |spec: &NewTask| {
            let lacks = node.lacks(spec, Load::default());

            assert_eq!(lacks.is_empty(), node.accepts(spec) && node.powered(spec), "{lacks:?}");

            lacks
        };

        assert!(lacks(&fitting).is_empty());

        let command = NewTask {
            command: Some("true".into()),
            ..fitting.clone()
        };
        let elsewhere = NewTask {
            runs_on: texts(&["node:new"]),
            ..fitting.clone()
        };
        let avoiding = NewTask {
            avoid: texts(&["node:old"]),
            ..fitting.clone()
        };
        let intolerant = NewTask {
            tolerates: texts(&[ON_BATTERY]),
            ..fitting.clone()
        };
        let plugged = NewTask {
            avoid: texts(&[ON_BATTERY]),
            ..fitting
        };

        assert_eq!(lacks(&command), ["support for shell commands"]);
        assert_eq!(lacks(&elsewhere), ["the label node:new"]);
        assert_eq!(lacks(&avoiding), ["a task that does not avoid node:old"]);
        assert_eq!(lacks(&intolerant), ["a task that tolerates gpu"]);
        assert_eq!(lacks(&plugged), ["a power supply: the node runs on its battery"]);
    }
}
