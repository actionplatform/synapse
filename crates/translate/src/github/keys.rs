pub const WORKFLOW_KEYS: &[&str] = &["name", "on", "env", "defaults", "jobs"];
pub const IGNORED_WORKFLOW_KEYS: &[&str] = &["permissions", "concurrency", "run-name"];
pub const JOB_KEYS: &[&str] = &[
    "name",
    "needs",
    "if",
    "runs-on",
    "strategy",
    "env",
    "defaults",
    "steps",
    "timeout-minutes",
    "continue-on-error",
    "container",
    "services",
    "outputs",
    "uses",
    "with",
    "secrets",
];
pub const IGNORED_JOB_KEYS: &[&str] = &["permissions", "concurrency", "environment"];
pub const STEP_KEYS: &[&str] = &[
    "id",
    "name",
    "if",
    "uses",
    "with",
    "run",
    "shell",
    "working-directory",
    "env",
    "continue-on-error",
    "timeout-minutes",
];
