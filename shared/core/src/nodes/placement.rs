use std::collections::{HashMap, HashSet};
use std::fmt;
use std::time::{Duration, Instant};

use http::StatusCode;
use serde::{Deserialize, Serialize};
use synapse_protocol::identity::now;
use synapse_protocol::tools::{Install, InstallOrder, InstallState};
use synapse_protocol::{NewTask, NodeLimits, RegisterRequest, NODE_PREFIX, ON_BATTERY};
use tokio::sync::watch;

use super::trust::QUORUM;
use super::usage::Meter;
use crate::limits::{refused, Denied, Refused};
use crate::state::Cluster;

/// How long a task waits for a node with free resources before it goes to one that only has them on paper.
pub const PATIENCE: Duration = Duration::from_secs(30);
pub const ONLINE: Duration = Duration::from_secs(15);
/// The use of the processors and of the memory, in percent, from which a machine is almost full.
const FULL_CPU: f32 = 95.0;
const FULL_MEMORY: u64 = 85;
/// How long a node that is almost full waits after a start before it takes one more command that reserves nothing.
const PACE: Duration = Duration::from_secs(30);
const MAX_REASONS: usize = 5;

const NO_PAIR: Denied = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "no two nodes of this cluster can run this task, and validation compares the results of two",
);
const NO_MEMORY: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "no node of this cluster has the memory this task asks for");
const NO_CPU: Denied =
    (StatusCode::UNPROCESSABLE_ENTITY, "no node of this cluster has the CPUs this task asks for together with its memory");
const NO_DISK: Denied = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "no node of this cluster has the disk this task asks for together with its memory and CPUs",
);

/// What the tasks a node is running have reserved.
#[derive(Clone, Copy, Default)]
pub struct Load {
    memory_mb: u64,
    cpu_millis: u64,
    disk_mb: u64,
    tasks: usize,
}

impl Load {
    pub fn add(&mut self, spec: &NewTask) {
        self.memory_mb = self.memory_mb.saturating_add(spec.limits.memory_mb);
        self.cpu_millis = self.cpu_millis.saturating_add(spec.cpu_millis);
        self.disk_mb = self.disk_mb.saturating_add(spec.disk_mb);
        self.tasks += 1;
    }
}

/// Why a node never runs a task.
#[derive(Clone, Copy, PartialEq)]
enum Refusal<'a> {
    Shell,
    Outside,
    Feature,
    Label(&'a str),
    Tool(&'a str),
    Avoided(&'a str),
    Taint(&'a str),
}

impl fmt::Display for Refusal<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shell => write!(f, "support for shell commands"),
            Self::Outside => write!(f, "a command in a container: name an image"),
            Self::Feature => write!(f, "a newer agent, because this one cannot pass files to a command"),
            Self::Label(label) => write!(f, "the label {label}"),
            Self::Tool(tool) => write!(f, "the tool {tool}"),
            Self::Avoided(label) => write!(f, "a task that does not avoid {label}"),
            Self::Taint(taint) => write!(f, "a task that tolerates {taint}"),
        }
    }
}

impl Refusal<'_> {
    fn reason(self) -> String {
        match self {
            Self::Shell => "shell commands are refused".into(),
            Self::Outside => "commands outside a container are refused: name an image".into(),
            Self::Feature => "the agent is too old to pass files to a command: update it".into(),
            Self::Label(label) => format!("the label {label} is missing"),
            Self::Tool(tool) => format!("the tool {tool} is missing"),
            Self::Avoided(label) => format!("the task avoids the label {label}"),
            Self::Taint(taint) => format!("the task does not tolerate the taint {taint}"),
        }
    }
}

fn reasons<'a>(refusals: impl IntoIterator<Item = Refusal<'a>>) -> String {
    let texts: Vec<String> = refusals.into_iter().take(MAX_REASONS).map(Refusal::reason).collect();

    texts.join(", ")
}

/// Names what every node refuses in a task or, when they have nothing in common, what each of them refuses.
fn no_node<'a>(agents: impl Iterator<Item = &'a Agent>, spec: &'a NewTask) -> Refused {
    let mut nodes: Vec<(&str, Vec<Refusal>)> =
        agents.map(|agent| (agent.request.name.as_str(), agent.refusals(spec).collect())).collect();

    nodes.sort_by_key(|(name, _)| *name);

    let common: Vec<Refusal> = nodes.first().map_or_else(Vec::new, |(_, first)| {
        first.iter().copied().filter(|refusal| nodes.iter().all(|(_, refusals)| refusals.contains(refusal))).collect()
    });

    let detail = if common.is_empty() {
        let each: Vec<String> =
            nodes.into_iter().take(MAX_REASONS).map(|(name, refusals)| format!("on {name}, {}", reasons(refusals))).collect();

        each.join("; ")
    } else {
        reasons(common)
    };

    (StatusCode::UNPROCESSABLE_ENTITY, format!("no node of this cluster accepts this task: {detail}"))
}

/// What the owner of the cluster decided about a node. It stays with the key of the node.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct Rules {
    /// Takes no new task, and finishes the ones it has.
    #[serde(default)]
    pub drained: bool,
    #[serde(default, skip_serializing_if = "NodeLimits::is_empty")]
    pub limits: NodeLimits,
    /// What the owner asked to install, the newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installs: Vec<Install>,
}

impl Rules {
    pub fn saved_limits(&self) -> Option<String> {
        if self.limits.is_empty() {
            return None;
        }

        serde_json::to_string(&self.limits).ok()
    }

    pub fn saved_installs(&self) -> Option<String> {
        if self.installs.is_empty() {
            return None;
        }

        serde_json::to_string(&self.installs).ok()
    }

    /// The installation that waits for the agent.
    pub fn order(&self) -> Option<InstallOrder> {
        let waiting = self.installs.last().filter(|install| install.state == InstallState::Pending)?;

        Some(InstallOrder {
            id: waiting.id.clone(),
            tool: waiting.tool.clone(),
        })
    }
}

pub struct Agent {
    pub request: RegisterRequest,
    pub last_seen: Instant,
    pub completed: u64,
    pub key: String,
    pub meter: Meter,
    pub rules: Rules,
    /// Takes no task until a rule of its owner allows it, and may be silent for long.
    pub paused: bool,
    /// When it last took a task.
    pub started: Option<Instant>,
    /// Tells the streams of the agent that an attempt stopped counting.
    pub lost: watch::Sender<()>,
}

impl Agent {
    pub(crate) fn new(key: String, request: RegisterRequest, rules: Rules) -> Self {
        Self {
            request,
            key,
            rules,
            last_seen: Instant::now(),
            completed: 0,
            meter: Meter::default(),
            paused: false,
            started: None,
            lost: watch::Sender::default(),
        }
    }

    fn has(&self, label: &str) -> bool {
        self.request.labels.iter().any(|known| known == label) || label.strip_prefix(NODE_PREFIX) == Some(&self.request.name)
    }

    fn refusals<'a>(&'a self, spec: &'a NewTask) -> impl Iterator<Item = Refusal<'a>> {
        let shell = (spec.command.is_some() && !self.request.shell).then_some(Refusal::Shell);
        let outside =
            (self.request.containers_only && spec.command.is_some() && spec.image.is_none()).then_some(Refusal::Outside);
        let known = |feature: &&str| self.request.features.iter().any(|known| known == feature);
        let feature = (!spec.features().iter().all(known)).then_some(Refusal::Feature);
        let labels = spec.runs_on.iter().filter(|label| !self.has(label));
        let found = |tool: &&String| self.request.tools.iter().any(|known| known.name == **tool);
        let tools = spec.requires.iter().filter(move |tool| !found(tool));
        let avoided = spec.avoid.iter().filter(|label| self.has(label));
        let taints = self.request.taints.iter().filter(|taint| *taint != ON_BATTERY && !spec.tolerates.contains(taint));

        shell
            .into_iter()
            .chain(outside)
            .chain(feature)
            .chain(labels.map(|label| Refusal::Label(label)))
            .chain(tools.map(|tool| Refusal::Tool(tool)))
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
        load.memory_mb.saturating_add(spec.limits.memory_mb) <= self.memory_mb()
    }

    fn has_cpu(&self, spec: &NewTask, load: Load) -> bool {
        load.cpu_millis.saturating_add(spec.cpu_millis) <= self.cpu_millis()
    }

    fn almost_full(&self) -> bool {
        self.meter.last(Instant::now()).is_some_and(|usage| {
            usage.cpu_percent.is_some_and(|percent| percent >= FULL_CPU)
                || (usage.memory_total_mb > 0
                    && usage.memory_used_mb >= (usage.memory_total_mb / 100).saturating_mul(FULL_MEMORY))
        })
    }

    /// Whether the node may start the task without asking too much of its machine. A command that reserves nothing starts
    /// alone, or some time after the one before when the machine is almost full.
    fn paces(&self, spec: &NewTask, load: Load) -> bool {
        let reserves = spec.command.is_none() || spec.cpu_millis > 0 || spec.limits.memory_mb > 0;

        reserves || load.tasks == 0 || self.started.is_none_or(|started| started.elapsed() >= PACE) || !self.almost_full()
    }

    fn free_disk_mb(&self) -> Option<u64> {
        self.meter.last(Instant::now()).and_then(|usage| usage.disk_free_mb)
    }

    /// Whether the last report shows the disk as free. A node that reports none does not count as having it.
    fn has_disk(&self, spec: &NewTask, load: Load) -> bool {
        spec.disk_mb == 0 || self.free_disk_mb().is_some_and(|free| load.disk_mb.saturating_add(spec.disk_mb) <= free)
    }

    /// Whether the disk may have the room once it is empty enough.
    fn may_have_disk(&self, spec: &NewTask) -> bool {
        let total = self.meter.last(Instant::now()).and_then(|usage| usage.disk_total_mb);

        total.is_none_or(|total| spec.disk_mb <= total)
    }

    pub fn lacks(&self, spec: &NewTask, load: Load) -> Vec<String> {
        let mut lacks = Vec::new();

        if self.paused {
            lacks.push("an end of its pause: the node is paused".to_string());
        } else if self.last_seen.elapsed() > ONLINE {
            lacks.push("a connection: the node is offline".to_string());
        }

        if self.rules.drained {
            lacks.push("a resume: the node is drained".to_string());
        }

        if let Some(hours) = self.rules.limits.hours.filter(|hours| !hours.contain(now())) {
            lacks.push(format!("its hours: the node takes tasks from {hours}"));
        }

        lacks.extend(self.refusals(spec).map(|refusal| refusal.to_string()));

        if !self.powered(spec) {
            lacks.push("a power supply: the node runs on its battery".to_string());
        }

        if !self.has_memory(spec, load) {
            let free = self.memory_mb().saturating_sub(load.memory_mb);

            lacks.push(format!("memory: {} MB asked, {free} MB not reserved", spec.limits.memory_mb));
        }

        if !self.has_cpu(spec, load) {
            let free = self.cpu_millis().saturating_sub(load.cpu_millis);

            lacks.push(format!("CPU: {} asked, {} not reserved", spec.cpu_millis as f64 / 1000.0, free as f64 / 1000.0));
        }

        if !self.paces(spec, load) {
            lacks.push(format!(
                "a calmer machine: its CPU or memory is almost full, so it starts one command without a reservation every {} seconds",
                PACE.as_secs()
            ));
        }

        if !self.has_disk(spec, load) {
            lacks.push(match self.free_disk_mb() {
                Some(free) => {
                    format!("disk: {} MB asked, {} MB free and not reserved", spec.disk_mb, free.saturating_sub(load.disk_mb))
                }
                None => format!("disk: {} MB asked, and the node does not report its free disk", spec.disk_mb),
            });
        }

        if load.tasks >= self.slots() {
            lacks.push("a free task slot".to_string());
        }

        lacks
    }

    pub fn holds(&self, spec: &NewTask, load: Load) -> bool {
        self.has_memory(spec, load) && self.has_cpu(spec, load) && self.has_disk(spec, load) && self.paces(spec, load)
    }

    /// Whether the machine is large enough for the task, whatever it runs or stores now.
    pub fn could_hold(&self, spec: &NewTask) -> bool {
        let empty = Load::default();

        self.has_memory(spec, empty) && self.has_cpu(spec, empty) && self.may_have_disk(spec)
    }

    fn machine_millis(&self) -> u64 {
        self.request.cpus as u64 * 1000
    }

    fn cpu_millis(&self) -> u64 {
        self.rules.limits.cpu_millis.map_or(self.machine_millis(), |limit| limit.min(self.machine_millis()))
    }

    fn memory_mb(&self) -> u64 {
        self.rules.limits.memory_mb.map_or(self.request.memory_mb, |limit| limit.min(self.request.memory_mb))
    }

    /// Whether the rules of the owner let the node take one more task now.
    pub fn open(&self, load: Load) -> bool {
        let limits = &self.rules.limits;

        !self.rules.drained && load.tasks < limits.tasks() && limits.hours.is_none_or(|hours| hours.contain(now()))
    }

    /// Whether the last report of the machine shows the resources as free. A node that reports nothing is trusted.
    fn relaxed(&self, spec: &NewTask) -> bool {
        let Some(usage) = self.meter.last(Instant::now()) else {
            return true;
        };

        let free_mb = usage.memory_total_mb.saturating_sub(usage.memory_used_mb);
        let has_cpu = usage.cpu_percent.is_none_or(|percent| {
            let idle = self.machine_millis() as f64 * f64::from(100.0 - percent) / 100.0;

            spec.cpu_millis as f64 <= idle
        });

        spec.limits.memory_mb <= free_mb && has_cpu
    }

    fn slots(&self) -> usize {
        self.meter.last(Instant::now()).map_or(1, |usage| usage.slots.max(1)).min(self.rules.limits.tasks())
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

        agent.open(load)
            && agent.accepts(spec)
            && agent.powered(spec)
            && agent.holds(spec, load)
            && agent.has_slot(load)
            && agent.relaxed(spec)
    })
}

impl Cluster {
    /// Refuses a task that no known node can run. A cluster without nodes accepts any task, and so does one
    /// restored a moment ago, because its nodes are still coming back.
    pub fn place(&self, spec: &NewTask) -> Result<(), Refused> {
        if spec.wait_for_node || self.settling() || self.agents.is_empty() {
            return Ok(());
        }

        let mut accepting = self.agents.values().filter(|agent| agent.accepts(spec)).peekable();

        if accepting.peek().is_none() {
            return Err(no_node(self.agents.values(), spec));
        }

        let empty = Load::default();
        let mut roomy = accepting.filter(|agent| agent.has_memory(spec, empty)).peekable();

        if roomy.peek().is_none() {
            return Err(refused(NO_MEMORY));
        }

        let mut fast = roomy.filter(|agent| agent.has_cpu(spec, empty)).peekable();

        if fast.peek().is_none() {
            return Err(refused(NO_CPU));
        }

        let able: HashSet<&str> = fast.filter(|agent| agent.could_hold(spec)).map(|agent| agent.key.as_str()).collect();

        if able.is_empty() {
            return Err(refused(NO_DISK));
        }

        if spec.validate && able.len() < QUORUM {
            return Err(refused(NO_PAIR));
        }

        Ok(())
    }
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
            rules: Rules::default(),
            paused: false,
            started: None,
            lost: watch::Sender::default(),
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
