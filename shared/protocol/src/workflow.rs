use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::is_zero;

fn one() -> u32 {
    1
}

fn hour() -> u64 {
    3600
}

/// What must have happened to the needs of a stage for it to run.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum When {
    #[default]
    Success,
    Failure,
    Always,
    Never,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct NewStage {
    pub name: String,
    /// Shown to people in place of the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Shown to people in place of the command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub when: When,
    /// The workflow goes on as if the stage had succeeded when it fails.
    #[serde(default)]
    pub optional: bool,
    /// Later stages read the result of a whole group in `SYNAPSE_RESULT_<group>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// Reads outputs for later stages from the log.
    #[serde(default)]
    pub reports: bool,
    #[serde(default = "one")]
    pub shards: u32,
    pub command: String,
    #[serde(default)]
    pub runs_on: Vec<String>,
    /// Tools the node must have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tolerates: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub memory_mb: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cpu_millis: u64,
    /// Free disk the node must have when a task starts.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub disk_mb: u64,
    #[serde(default = "hour")]
    pub timeout_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    #[serde(default)]
    pub wait_for_node: bool,
    /// The digest of the project the command starts in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Patterns of the files the command leaves for the client, such as `dist/*.whl`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    /// Returns the changes the command made to the project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub patch: bool,
    /// Names a folder of the machine that stays between tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<String>,
    /// Stages among `needs` whose files the command finds in `needs/<stage>/<shard>/`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files_from: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct NewWorkflow {
    pub stages: Vec<NewStage>,
    /// Names the request, so that sending it again does not run it twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_key: Option<String>,
    /// The application that sent the workflow. The server fills it in, whatever the client says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NewWorkflowResponse {
    pub id: String,
    /// The request was sent before with the same key, and nothing new was created.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeated: bool,
    /// Bytes left in the storage of the cluster, only when it is almost full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_left_bytes: Option<u64>,
}

/// One stage as it stands now.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct StageInfo {
    pub name: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub runs_on: Vec<String>,
    #[serde(default)]
    pub image: Option<String>,
    pub shards: u32,
    /// `waiting`, `queued`, `running`, `done`, `failed`, `skipped` or `cancelled`.
    pub state: String,
    /// Why the stage waits or ended this way, when there is more to say.
    #[serde(default)]
    pub reason: Option<String>,
    /// The job that holds its tasks, once the stage was started.
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub shards_done: usize,
    #[serde(default)]
    pub shards_failed: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct WorkflowSummary {
    pub id: String,
    /// `running`, `done`, `failed` or `cancelled`.
    pub status: String,
    pub created_ms: u64,
    pub finished_ms: Option<u64>,
    pub stages: usize,
    pub settled: usize,
    /// The application that sent it, or nothing when the owner did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct WorkflowInfo {
    pub id: String,
    pub status: String,
    pub created_ms: u64,
    pub finished_ms: Option<u64>,
    pub now: u64,
    pub stages: Vec<StageInfo>,
    /// The application that sent it, or nothing when the owner did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
}
