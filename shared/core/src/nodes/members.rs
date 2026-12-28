use std::collections::HashMap;
use std::time::{Duration, Instant};

use http::StatusCode;
use synapse_protocol::identity::valid_device;
use synapse_protocol::tools::{installable, Tool, CATALOG};
use synapse_protocol::{incompatible, NodeInfo, NodeLabels, RegisterRequest, LEASE_SECS};
use tokio::sync::watch;

use super::placement::{Agent, Rules, ONLINE};
use super::usage::Meter;
use super::{NO_AGENT, REPLACED};
use crate::jobs::{Status, RUNNING};
use crate::journal::Change;
use crate::limits::{Denied, MAX_NAME};
use crate::state::{Cluster, Store};

const MAX_REPLACED: usize = 1000;
const MAX_LABELS: usize = 100;
const GONE_SECS: u64 = 30;
const FORGET_AGENT: Duration = Duration::from_secs(600);
/// A paused phone sleeps, and reports about every 15 minutes.
const FORGET_PAUSED: Duration = Duration::from_secs(3600);

const TOO_LONG: Denied = (StatusCode::BAD_REQUEST, "the name or the labels of the node are too long");

fn check_tools(tools: &[Tool]) -> Result<(), Denied> {
    let long = |tool: &Tool| tool.name.len() > MAX_NAME || tool.version.len() > MAX_NAME;

    if tools.len() > MAX_LABELS || tools.iter().any(long) {
        return Err(TOO_LONG);
    }

    Ok(())
}

/// Checks what a node says about itself. Only one that brings the token of the cluster names its device.
pub fn check_registration(request: &mut RegisterRequest, trusted: bool) -> Result<(), Denied> {
    if let Some(reason) = incompatible(request.protocol) {
        return Err((StatusCode::UPGRADE_REQUIRED, reason));
    }

    let texts = [&request.name, &request.os, &request.arch];

    let names = request.labels.iter().chain(&request.taints);

    if names.clone().count() > MAX_LABELS || texts.into_iter().chain(names).any(|text| text.len() > MAX_NAME) {
        return Err(TOO_LONG);
    }

    check_tools(&request.tools)?;

    request.device = request.device.take().filter(|device| trusted && valid_device(device));

    Ok(())
}

impl Cluster {
    pub fn owns(&self, key: Option<&str>, agent_id: &str) -> bool {
        self.agents.get(agent_id).is_some_and(|agent| key == Some(agent.key.as_str()))
    }

    /// Why an agent id is not known.
    pub fn missing(&self, agent_id: &str) -> Denied {
        if self.replaced.iter().any(|replaced| replaced == agent_id) {
            REPLACED
        } else {
            NO_AGENT
        }
    }

    pub fn rule(&mut self, key: &str, rules: &Rules) {
        for agent in self.agents.values_mut().filter(|agent| agent.key == key) {
            agent.rules = rules.clone();
        }

        self.offer();
    }

    /// Forgets the agents, the reputation and the unconfirmed results of a revoked key, and gives the tasks it holds to other nodes.
    pub fn expel(&mut self, key: &str, delay: Duration) {
        let gone: Vec<String> = self.agents.iter().filter(|(_, agent)| agent.key == key).map(|(id, _)| id.clone()).collect();

        self.take_back(&gone, "node revoked", delay);

        let doubted: Vec<u64> =
            self.tasks.iter().filter(|(_, task)| !task.finished() && task.voted(key)).map(|(id, _)| *id).collect();

        for id in doubted {
            if let Some(task) = self.tasks.get_mut(&id) {
                task.votes.retain(|vote| vote.node != key);
            }

            self.record_task(id);
        }

        self.trust.remove(key);
        self.journal.record(|| Change::DropTrust {
            cluster: self.id.clone(),
            node: key.to_string(),
        });

        for id in gone {
            self.agents.remove(&id);
            self.dismiss(&id);
        }

        self.recount();
        self.offer();
    }

    /// Takes an agent out of the cluster.
    pub fn part(&mut self, agent_id: &str, reason: &str, delay: Duration) -> Option<Agent> {
        self.take_back(&[agent_id.to_string()], reason, delay);

        let agent = self.agents.remove(agent_id);

        self.dismiss(agent_id);
        self.recount();
        self.offer();

        agent
    }

    /// Takes out the agents that the same key or the same device left behind. They stop when they ask for a task.
    pub(crate) fn replace(&mut self, key: &str, device: Option<&str>, delay: Duration) -> Vec<Agent> {
        let old: Vec<String> = self
            .agents
            .iter()
            .filter(|(_, agent)| agent.key == key || (device.is_some() && agent.request.device.as_deref() == device))
            .map(|(id, _)| id.clone())
            .collect();

        for id in &old {
            if self.replaced.len() >= MAX_REPLACED {
                self.replaced.pop_front();
            }

            self.replaced.push_back(id.clone());
        }

        old.iter().filter_map(|id| self.part(id, "the node joined again", delay)).collect()
    }

    fn owned(&mut self, key: Option<&str>, agent_id: &str) -> Result<&mut Agent, Denied> {
        self.known(key, agent_id)?;

        self.agents.get_mut(agent_id).ok_or(NO_AGENT)
    }

    /// Refuses an agent id that is not of this key, and tells why.
    pub fn known(&self, key: Option<&str>, agent_id: &str) -> Result<(), Denied> {
        self.owns(key, agent_id).then_some(()).ok_or_else(|| self.missing(agent_id))
    }

    pub fn paused(&self, agent_id: &str) -> bool {
        self.agents.get(agent_id).is_some_and(|agent| agent.paused)
    }

    pub fn resume(&mut self, agent_id: &str) {
        if let Some(agent) = self.agents.get_mut(agent_id) {
            agent.paused = false;
        }
    }

    pub fn set_paused(&mut self, key: Option<&str>, agent_id: &str, paused: bool) -> Result<(), Denied> {
        let agent = self.owned(key, agent_id)?;

        agent.paused = paused;

        if paused {
            agent.last_seen = Instant::now();
            self.dismiss(agent_id);
        }

        Ok(())
    }

    pub(crate) fn forget_silent_agents(&mut self) {
        let gone: Vec<String> = self
            .agents
            .iter()
            .filter(|(id, agent)| {
                let patience = if agent.paused { FORGET_PAUSED } else { FORGET_AGENT };

                agent.last_seen.elapsed() >= patience && self.running(id) == 0
            })
            .map(|(id, _)| id.clone())
            .collect();

        for id in gone {
            self.agents.remove(&id);
        }
    }

    /// The nodes that are here, or left a moment ago. Only the owner sees who asked for an installation.
    pub fn nodes(&self, grace: Duration, owner: bool) -> Vec<NodeInfo> {
        let mut counts: HashMap<&str, usize> = HashMap::new();

        for (_, task) in self.tasks.of(RUNNING) {
            if let Status::Leased { agent, .. } = &task.status {
                *counts.entry(agent).or_default() += 1;
            }
        }

        let running = |id: &str| counts.get(id).copied().unwrap_or_default();

        let mut list: Vec<NodeInfo> = self
            .agents
            .iter()
            .map(|(id, agent)| (id, agent, agent.last_seen.elapsed().as_secs(), running(id)))
            .filter(|(_, agent, idle, running)| {
                let listed = if agent.paused { FORGET_PAUSED.as_secs() } else { GONE_SECS };

                *idle <= listed || *running > 0
            })
            .map(|(id, agent, idle, running)| {
                let (usage, history) = agent.meter.read(Instant::now());
                let state = match idle {
                    _ if agent.paused => "paused",
                    idle if idle <= ONLINE.as_secs() && running > 0 => "busy",
                    idle if idle <= ONLINE.as_secs() => "online",
                    idle if idle <= LEASE_SECS + grace.as_secs() => "unknown",
                    _ => "lost",
                };

                NodeInfo {
                    agent_id: id.clone(),
                    name: agent.request.name.clone(),
                    os: agent.request.os.clone(),
                    arch: agent.request.arch.clone(),
                    cpus: agent.request.cpus,
                    memory_mb: agent.request.memory_mb,
                    state: state.into(),
                    running,
                    completed: agent.completed,
                    last_seen_secs: idle,
                    shell: agent.request.shell,
                    key: agent.key.chars().take(12).collect(),
                    labels: agent.request.labels.clone(),
                    taints: agent.request.taints.clone(),
                    on_battery: agent.request.on_battery,
                    containers_only: agent.request.containers_only,
                    drained: agent.rules.drained,
                    limits: agent.rules.limits.clone(),
                    reputation: self.reputation(&agent.key),
                    usage,
                    history,
                    tools: agent.request.tools.clone(),
                    remote_install: agent.request.remote_install,
                    installable: CATALOG
                        .iter()
                        .filter(|entry| agent.request.remote_install && installable(&agent.request.os, entry.name))
                        .filter(|entry| agent.request.tools.iter().all(|tool| tool.name != entry.name))
                        .map(|entry| entry.name.to_string())
                        .collect(),
                    installs: if owner { agent.rules.installs.clone() } else { Vec::new() },
                }
            })
            .collect();

        list.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));

        list
    }
}

impl Store {
    /// Adds a node, in the place of the one its key or its device already has. Answers its rules.
    pub fn register(
        &mut self,
        id: &str,
        key: &str,
        request: RegisterRequest,
        mut rules: Rules,
    ) -> Result<(String, Rules), Denied> {
        let delay = self.limits.retry_delay;
        let old = self.get_mut(id).map_or_else(Vec::new, |cluster| cluster.replace(key, request.device.as_deref(), delay));
        let completed = old.iter().map(|agent| agent.completed).sum();

        rules.drained |= old.iter().any(|agent| agent.rules.drained);

        if let Some(agent) = old.iter().find(|agent| rules.limits.is_empty() && !agent.rules.limits.is_empty()) {
            rules.limits = agent.rules.limits.clone();
        }

        if self.get(id).map_or(0, |cluster| cluster.agents.len()) >= self.limits.cluster_nodes {
            return Err((StatusCode::TOO_MANY_REQUESTS, "this cluster has reached its node limit"));
        }

        if self.total(|cluster| cluster.agents.len()) >= self.limits.total_nodes {
            return Err((StatusCode::TOO_MANY_REQUESTS, "this server has reached its node limit"));
        }

        let cluster = self.open(id);
        cluster.next_agent += 1;

        let agent_id = format!("a-{}", cluster.next_agent);

        cluster.agents.insert(
            agent_id.clone(),
            Agent {
                request,
                key: key.to_string(),
                last_seen: Instant::now(),
                completed,
                meter: Meter::default(),
                rules: rules.clone(),
                paused: false,
                started: None,
                lost: watch::Sender::default(),
            },
        );

        Ok((agent_id, rules))
    }

    /// Shuts out the node of a revoked key.
    pub fn expel(&mut self, id: &str, key: &str) {
        let delay = self.limits.retry_delay;

        if let Some(cluster) = self.get_mut(id) {
            cluster.expel(key, delay);
        }

        self.advance(id);
    }

    /// Changes the labels of a node in place, so that it keeps its id and its tasks.
    pub fn relabel(&mut self, id: &str, key: Option<&str>, agent_id: &str, update: NodeLabels) -> Result<(), Denied> {
        check_tools(&update.tools)?;

        let cluster = self.get_mut(id).ok_or(NO_AGENT)?;
        let agent = cluster.owned(key, agent_id)?;
        let count = update.labels.len() + agent.request.taints.len();

        if count > MAX_LABELS || update.labels.iter().any(|label| label.len() > MAX_NAME) {
            return Err(TOO_LONG);
        }

        agent.request.labels = update.labels;
        agent.request.tools = update.tools;
        agent.request.remote_install = update.remote_install;
        cluster.offer();
        self.advance(id);

        Ok(())
    }

    /// Takes out a node that says it leaves.
    pub fn leave(&mut self, id: &str, key: Option<&str>, agent_id: &str) -> Result<(), Denied> {
        let delay = self.limits.retry_delay;
        let cluster = self.get_mut(id).ok_or(NO_AGENT)?;

        cluster.known(key, agent_id)?;
        cluster.part(agent_id, "the node left", delay);
        self.advance(id);

        Ok(())
    }
}
