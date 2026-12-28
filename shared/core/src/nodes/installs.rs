use http::StatusCode;
use synapse_protocol::identity::{create_nonce, now};
use synapse_protocol::tools::{entry_of, installable, Install, InstallReport, InstallState};

use super::placement::Rules;
use crate::limits::Denied;
use crate::state::Cluster;

const KEPT: usize = 5;
const LOG_CHARS: usize = 4096;
/// An installation that never ended stops blocking the next one after this long.
const GIVEN_UP_MS: u64 = 30 * 60 * 1000;

const UNKNOWN_TOOL: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "this tool is not in the catalog");
pub const NOT_CONNECTED: Denied = (StatusCode::NOT_FOUND, "no connected node has this key");
const NOT_ALLOWED: Denied = (
    StatusCode::CONFLICT,
    "this machine does not allow remote installation, or its agent cannot install: run it as root, or allow sudo without a password",
);
const NOT_HERE: Denied = (StatusCode::UNPROCESSABLE_ENTITY, "Synapse cannot install this tool on the system of this machine");
const BUSY: Denied = (StatusCode::CONFLICT, "this machine is already installing a tool");

/// The name of a tool as the catalog writes it.
pub fn known_tool(name: &str) -> Result<&'static str, Denied> {
    entry_of(name).map(|entry| entry.name).ok_or(UNKNOWN_TOOL)
}

impl Cluster {
    /// Whether the node with this key can install a tool now.
    pub fn may_install(&self, prefix: &str, tool: &str) -> Result<(), Denied> {
        let asked_ms = now() * 1000;
        let agent =
            self.agents.values().find(|agent| !prefix.is_empty() && agent.key.starts_with(prefix)).ok_or(NOT_CONNECTED)?;

        if !agent.request.remote_install {
            return Err(NOT_ALLOWED);
        }

        if !installable(&agent.request.os, tool) {
            return Err(NOT_HERE);
        }

        let busy = |install: &Install| !install.finished() && asked_ms.saturating_sub(install.requested_ms) < GIVEN_UP_MS;

        if agent.rules.installs.iter().any(busy) {
            return Err(BUSY);
        }

        Ok(())
    }
}

impl Rules {
    /// Asks the node to install a tool, which it learns with its next report.
    pub fn ask(&mut self, tool: &str, requested_by: String) {
        self.installs.push(Install {
            id: create_nonce(),
            tool: tool.into(),
            requested_by,
            requested_ms: now() * 1000,
            ..Install::default()
        });

        let extra = self.installs.len().saturating_sub(KEPT);
        self.installs.drain(..extra);
    }

    /// Keeps what the node tells about an installation.
    pub fn told(&mut self, told: InstallReport) {
        let skip = told.log.chars().count().saturating_sub(LOG_CHARS);
        let log: String = told.log.chars().skip(skip).collect();

        let Some(install) = self.installs.iter_mut().find(|install| install.id == told.id) else {
            return;
        };

        install.state = told.state;
        install.log = log;
        install.finished_ms = install.finished().then(|| now() * 1000).filter(|_| told.state != InstallState::Running);
    }

    /// Ends the installations that an agent left open when it started again.
    pub fn end_interrupted_installs(&mut self) {
        for install in self.installs.iter_mut().filter(|install| install.state == InstallState::Running) {
            install.state = InstallState::Failed;
            install.log.push_str("\nthe agent started again before it told the end");
            install.finished_ms = Some(now() * 1000);
        }
    }
}
