use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use base64::prelude::{Engine, BASE64_STANDARD};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use synapse_protocol::workflow::{NewStage, NewWorkflow, StageInfo, When, WorkflowInfo, WorkflowSummary};
use synapse_protocol::{LimitsSpec, NewTask, Variables, MAX_RETRIES, SHELLS};

use crate::jobs::{Jobs, DONE, FAILED};
use crate::state::{millis, Weighed, ITEM_BYTES};

/// The group of the workflows that go on.
pub(crate) const OPEN: usize = 0;

const MAX_STAGE_NAME: usize = 100;
const MAX_TEXT: usize = 1000;
const MAX_OUTPUTS: usize = 64 << 10;
const TEXT_BYTES: usize = 64;
const SUMMARY: usize = 200;
const OUTPUT_MARK: &str = "::synapse-output::";
/// The variable that differs between the tasks of a stage.
pub(crate) const SHARD: &str = "SYNAPSE_SHARD";
const SKIPPED_MARK: &str = "::synapse-skipped::";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Waiting,
    Running,
    Done,
    Failed,
    Skipped,
    Cancelled,
}

impl State {
    pub fn settled(self) -> bool {
        !matches!(self, Self::Waiting | Self::Running)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct Stage {
    state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

/// What a restarted server needs to go on.
#[derive(Serialize, Deserialize, Default)]
struct Progress {
    stages: BTreeMap<String, Stage>,
    #[serde(default)]
    outputs: BTreeMap<String, String>,
    #[serde(default)]
    cancelled: bool,
    #[serde(default)]
    finished_ms: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    Run,
    Skip,
    Wait,
}

/// The outputs a stage printed for the next ones.
#[derive(Debug, PartialEq, Default)]
pub struct Report {
    outputs: Vec<(String, String)>,
    skipped: bool,
}

impl Report {
    pub fn read(log: &[u8]) -> Self {
        let mut report = Self::default();

        for line in log.split(|byte| *byte == b'\n') {
            let Ok(line) = std::str::from_utf8(line) else {
                continue;
            };

            let line = line.strip_suffix('\r').unwrap_or(line);

            if line == SKIPPED_MARK {
                report.skipped = true;
            }

            let Some((name, value)) = line.strip_prefix(OUTPUT_MARK).and_then(|rest| rest.split_once("::")) else {
                continue;
            };

            let Ok(value) = BASE64_STANDARD.decode(value) else {
                continue;
            };

            if word(name) {
                report.outputs.push((name.to_string(), String::from_utf8_lossy(&value).into_owned()));
            }
        }

        report
    }
}

fn word(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_STAGE_NAME && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Backslashes travel as the character 1, because shells on Windows change them in variables.
fn pack(text: &str) -> String {
    text.replace('\\', "\u{1}")
}

/// Files by their digest, and last the project that names them.
pub type Contents = Arc<[(String, Bytes)]>;

pub struct Workflow {
    pub spec: Arc<NewWorkflow>,
    progress: Progress,
    /// What the stages that wait for room will take from the stages before them.
    prepared: BTreeMap<String, Contents>,
    pub created: SystemTime,
    pub changed: SystemTime,
    size: u64,
}

impl Weighed for Workflow {
    type Moment = SystemTime;
    type Kind = ();

    fn weight(&self) -> u64 {
        ITEM_BYTES + self.size()
    }

    fn group(&self) -> Option<usize> {
        (!self.finished()).then_some(OPEN)
    }

    fn aging(&self) -> Option<(usize, SystemTime)> {
        self.finished().then_some((0, self.changed))
    }
}

impl Workflow {
    pub fn new(spec: NewWorkflow, sent: u64) -> Self {
        let now = SystemTime::now();
        let stages = spec.stages.iter().map(|stage| (stage.name.clone(), Stage::default())).collect();

        let texts: usize = spec
            .stages
            .iter()
            .map(|stage| {
                8 + stage.needs.len()
                    + stage.runs_on.len()
                    + stage.artifacts.len()
                    + stage.files_from.len()
                    + stage.groups.len()
                    + 2 * stage.env.len()
            })
            .sum();

        Self {
            size: sent + (TEXT_BYTES * texts) as u64,
            spec: Arc::new(spec),
            progress: Progress {
                stages,
                ..Progress::default()
            },
            prepared: BTreeMap::new(),
            created: now,
            changed: now,
        }
    }

    pub fn restore(spec: &str, progress: &str, created: SystemTime, changed: SystemTime) -> serde_json::Result<Self> {
        let mut workflow = Self::new(serde_json::from_str(spec)?, spec.len() as u64);

        workflow.progress = serde_json::from_str(progress)?;
        workflow.created = created;
        workflow.changed = changed;

        Ok(workflow)
    }

    pub fn text(&self) -> String {
        serde_json::to_string(self.spec.as_ref()).unwrap_or_default()
    }

    pub fn progress(&self) -> String {
        serde_json::to_string(&self.progress).unwrap_or_default()
    }

    pub fn size(&self) -> u64 {
        let outputs: usize = self.progress.outputs.iter().map(|(name, value)| name.len() + value.len() + TEXT_BYTES).sum();

        let prepared: usize = self
            .prepared
            .values()
            .map(|contents| TEXT_BYTES * contents.len() + contents.last().map_or(0, |(_, project)| project.len()))
            .sum();

        self.size + (outputs + prepared) as u64
    }

    pub fn prepared(&self, stage: &str) -> Option<Contents> {
        self.prepared.get(stage).cloned()
    }

    pub fn prepare(&mut self, stage: &str, contents: Contents) {
        self.prepared.insert(stage.to_string(), contents);
    }

    pub fn state(&self, name: &str) -> State {
        self.progress.stages.get(name).map_or(State::Waiting, |stage| stage.state)
    }

    pub fn set(&mut self, name: &str, state: State, reason: Option<String>) {
        self.changed = SystemTime::now();
        self.prepared.remove(name);
        self.progress.stages.insert(name.to_string(), Stage { state, reason });

        if self.progress.stages.values().all(|stage| stage.state.settled()) {
            self.progress.finished_ms = Some(millis(self.changed));
        }
    }

    /// Says why a stage has not started yet, without changing its state.
    pub fn explain(&mut self, name: &str, reason: &str) {
        if let Some(stage) = self.progress.stages.get_mut(name) {
            stage.reason = Some(reason.to_string());
        }
    }

    pub fn finished(&self) -> bool {
        self.progress.finished_ms.is_some()
    }

    pub fn cancel(&mut self) {
        self.progress.cancelled = true;

        let open: Vec<String> =
            self.progress.stages.iter().filter(|(_, stage)| !stage.state.settled()).map(|(name, _)| name.clone()).collect();

        for name in open {
            self.set(&name, State::Cancelled, None);
        }
    }

    fn stage(&self, name: &str) -> Option<&NewStage> {
        self.spec.stages.iter().find(|stage| stage.name == name)
    }

    fn broken(&self, stage: &NewStage) -> bool {
        self.state(&stage.name) == State::Failed && !stage.optional
    }

    fn passed(&self, name: &str) -> bool {
        match self.state(name) {
            State::Done => true,
            State::Failed => self.stage(name).is_some_and(|stage| stage.optional),
            _ => false,
        }
    }

    /// Whether a stage failed among `needs` or anything they depend on.
    fn failed_before(&self, needs: &[String]) -> bool {
        let mut open: Vec<&str> = needs.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();

        while let Some(name) = open.pop() {
            let Some(stage) = self.stage(name).filter(|_| seen.insert(name)) else {
                continue;
            };

            if self.broken(stage) {
                return true;
            }

            open.extend(stage.needs.iter().map(String::as_str));
        }

        false
    }

    pub fn decide(&self, stage: &NewStage) -> Decision {
        if stage.when == When::Never {
            return Decision::Skip;
        }

        if !stage.needs.iter().all(|need| self.state(need).settled()) {
            return Decision::Wait;
        }

        let run = match stage.when {
            When::Always => true,
            When::Success => stage.needs.iter().all(|need| self.passed(need)),
            When::Failure => self.failed_before(&stage.needs),
            When::Never => false,
        };

        if run {
            Decision::Run
        } else {
            Decision::Skip
        }
    }

    /// What a stage can read about the ones before it.
    fn facts(&self, id: &str, stage: &NewStage) -> BTreeMap<String, String> {
        let mut facts = self.progress.outputs.clone();
        let mut groups: BTreeMap<&str, Vec<&NewStage>> = BTreeMap::new();
        let passed = stage.needs.iter().all(|need| self.passed(need));

        facts.insert("SYNAPSE_RUN".into(), id.strip_prefix("wf-").unwrap_or(id).into());
        facts.insert("SYNAPSE_NEEDS".into(), if passed { "success" } else { "failure" }.into());

        for member in &self.spec.stages {
            for group in &member.groups {
                groups.entry(group).or_default().push(member);
            }
        }

        for (group, members) in groups {
            if !members.iter().all(|member| self.state(&member.name).settled()) {
                continue;
            }

            let result = if members.iter().any(|member| self.broken(member)) {
                "failure"
            } else if members.iter().all(|member| self.state(&member.name) == State::Skipped) {
                "skipped"
            } else {
                "success"
            };

            facts.insert(format!("SYNAPSE_RESULT_{group}"), result.into());
        }

        facts
    }

    /// The tasks of a stage, one for each shard.
    pub fn tasks(&self, id: &str, stage: &NewStage) -> Vec<NewTask> {
        let mut variables = self.facts(id, stage);

        variables.extend(stage.env.clone());
        variables.insert("SYNAPSE_SHARDS".into(), stage.shards.to_string());

        let variables = Arc::new(variables);

        (1..=stage.shards)
            .map(|shard| {
                let mut task = task(stage, &job(id, &stage.name));

                task.application = self.spec.application.clone();
                task.env = Variables::sharing(variables.clone());
                task.env.insert(SHARD, shard.to_string());

                task
            })
            .collect()
    }

    /// Keeps the outputs of a stage that ended. Tells whether the stage skipped its own work.
    pub fn take(&mut self, stage: &NewStage, report: Report) -> Result<bool, &'static str> {
        let Some(group) = stage.groups.last() else {
            return Ok(report.skipped);
        };

        let kept: usize = self.progress.outputs.iter().map(|(name, value)| name.len() + value.len()).sum();
        let added: usize = report.outputs.iter().map(|(name, value)| group.len() + name.len() + value.len()).sum();

        if kept + added > MAX_OUTPUTS {
            return Err("the outputs of the workflow are larger than 64 KiB");
        }

        for (name, value) in report.outputs {
            self.progress.outputs.insert(format!("SYNAPSE_OUTPUT_{group}_{name}"), pack(&value));
        }

        Ok(report.skipped)
    }

    pub fn status(&self) -> &'static str {
        if !self.finished() {
            "running"
        } else if self.progress.cancelled {
            "cancelled"
        } else if self.spec.stages.iter().any(|stage| self.broken(stage)) {
            "failed"
        } else {
            "done"
        }
    }

    pub fn summary(&self, id: &str) -> WorkflowSummary {
        WorkflowSummary {
            id: id.to_string(),
            status: self.status().into(),
            created_ms: millis(self.created),
            finished_ms: self.progress.finished_ms,
            stages: self.spec.stages.len(),
            settled: self.progress.stages.values().filter(|stage| stage.state.settled()).count(),
            application: self.spec.application.clone(),
        }
    }

    pub fn info(&self, id: &str, jobs: &Jobs) -> WorkflowInfo {
        WorkflowInfo {
            id: id.to_string(),
            status: self.status().into(),
            created_ms: millis(self.created),
            finished_ms: self.progress.finished_ms,
            now: millis(SystemTime::now()),
            stages: self.spec.stages.iter().map(|stage| self.stage_info(id, stage, jobs)).collect(),
            application: self.spec.application.clone(),
        }
    }

    fn stage_info(&self, id: &str, stage: &NewStage, jobs: &Jobs) -> StageInfo {
        let job_id = job(id, &stage.name);
        let stat = jobs.get(&job_id);
        let progress = self.progress.stages.get(&stage.name).cloned().unwrap_or_default();

        let state = match progress.state {
            State::Running if stat.is_some_and(|stat| stat.started.is_none()) => "queued",
            state => state.label(),
        };

        StageInfo {
            name: stage.name.clone(),
            label: stage.label.clone(),
            summary: stage.summary.clone().unwrap_or_else(|| stage.command.chars().take(SUMMARY).collect()),
            needs: stage.needs.clone(),
            runs_on: stage.runs_on.clone(),
            image: stage.image.clone(),
            shards: stage.shards,
            state: state.into(),
            reason: progress.reason,
            shards_done: stat.map_or(0, |stat| stat.counts[DONE]),
            shards_failed: stat.map_or(0, |stat| stat.counts[FAILED]),
            job_id: stat.map(|_| job_id),
        }
    }
}

pub fn job(workflow: &str, stage: &str) -> String {
    format!("{workflow}-{stage}")
}

/// The task of a stage, without what only a running workflow knows.
pub fn task(stage: &NewStage, job_id: &str) -> NewTask {
    let mut runs_on = stage.runs_on.clone();

    if stage.image.is_some() {
        runs_on.push("docker".into());
    }

    if stage.shell.as_deref() == Some("cmd") {
        runs_on.push("windows".into());
    }

    runs_on.sort();
    runs_on.dedup();

    let awaited = || (!stage.files_from.is_empty()).then(String::new);

    NewTask {
        job_id: job_id.to_string(),
        module_sha: String::new(),
        args: Vec::new(),
        input_names: Vec::new(),
        limits: LimitsSpec {
            memory_mb: stage.memory_mb,
            fuel: 0,
            timeout_secs: stage.timeout_secs,
        },
        command: Some(stage.command.clone()),
        runs_on,
        image: stage.image.clone(),
        shell: stage.shell.clone(),
        env: stage.env.clone().into(),
        wait_for_node: stage.wait_for_node,
        validate: false,
        retries: stage.retries,
        cpu_millis: stage.cpu_millis,
        disk_mb: stage.disk_mb,
        avoid: stage.avoid.clone(),
        tolerates: stage.tolerates.clone(),
        project: stage.project.clone().or_else(awaited),
        artifacts: stage.artifacts.clone(),
        patch: stage.patch,
        cache: stage.cache.clone(),
        request_key: None,
        requires: stage.requires.clone(),
        application: None,
    }
}

fn check_stage(stage: &NewStage) -> Result<(), String> {
    let name = &stage.name;
    let texts = [&stage.label, &stage.summary];

    if name.is_empty() || name.len() > MAX_STAGE_NAME || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!("stage name {name:?} may only use letters, digits, '-' and '_', at most {MAX_STAGE_NAME}"));
    }

    if stage.command.trim().is_empty() {
        return Err(format!("stage {name} has no command"));
    }

    if stage.shards == 0 {
        return Err(format!("stage {name}: shards must be at least 1"));
    }

    if stage.retries.is_some_and(|retries| retries > MAX_RETRIES) {
        return Err(format!("stage {name}: at most {MAX_RETRIES} retries"));
    }

    if let Some(reason) = synapse_protocol::tools::unknown(&stage.requires) {
        return Err(format!("stage {name}: {reason}"));
    }

    if stage.shell.as_ref().is_some_and(|shell| !SHELLS.contains(&shell.as_str())) {
        return Err(format!("stage {name}: the shell is one of {SHELLS:?}"));
    }

    if texts.into_iter().flatten().any(|text| text.len() > MAX_TEXT) {
        return Err(format!("stage {name}: the label or the summary is too long"));
    }

    if let Some(need) = stage.files_from.iter().find(|need| !stage.needs.contains(need)) {
        return Err(format!("stage {name} takes files from {need}, which is not in its needs"));
    }

    if let Err(error) = task(stage, "").check_files() {
        return Err(format!("stage {name}: {error}"));
    }

    if !stage.groups.iter().all(|group| word(group)) {
        return Err(format!("stage {name}: a group may only use letters, digits and '_'"));
    }

    Ok(())
}

pub fn check(workflow: &NewWorkflow) -> Result<(), String> {
    let mut open: HashMap<&str, &[String]> = HashMap::new();

    if workflow.stages.is_empty() {
        return Err("the workflow has no stages".into());
    }

    for stage in &workflow.stages {
        check_stage(stage)?;

        if open.insert(&stage.name, &stage.needs).is_some() {
            return Err(format!("two stages are named {}", stage.name));
        }
    }

    for stage in &workflow.stages {
        if let Some(need) = stage.needs.iter().find(|need| !open.contains_key(need.as_str())) {
            return Err(format!("stage {} needs unknown stage {need}", stage.name));
        }

        let silent = |need: &&NewStage| need.artifacts.is_empty() && !need.patch;

        if let Some(need) = workflow.stages.iter().filter(|need| stage.files_from.contains(&need.name)).find(silent) {
            return Err(format!("stage {} takes files from {}, which has no artifacts and no patch", stage.name, need.name));
        }
    }

    let mut resolved: BTreeSet<&str> = BTreeSet::new();

    while !open.is_empty() {
        let next: Vec<&str> = open
            .iter()
            .filter(|(_, needs)| needs.iter().all(|need| resolved.contains(need.as_str())))
            .map(|(name, _)| *name)
            .collect();

        if next.is_empty() {
            return Err("the workflow has a dependency cycle".into());
        }

        for name in next {
            open.remove(name);
            resolved.insert(name);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(name: &str, needs: &[&str]) -> NewStage {
        NewStage {
            name: name.into(),
            needs: needs.iter().map(|need| need.to_string()).collect(),
            command: "true".into(),
            shards: 1,
            ..NewStage::default()
        }
    }

    fn workflow(stages: Vec<NewStage>) -> Workflow {
        let spec = NewWorkflow {
            stages,
            ..NewWorkflow::default()
        };

        check(&spec).unwrap();

        Workflow::new(spec, 0)
    }

    fn decide(workflow: &Workflow, name: &str) -> Decision {
        workflow.decide(workflow.stage(name).unwrap())
    }

    #[test]
    fn a_stage_waits_for_its_needs_and_is_skipped_after_a_failure() {
        let mut workflow = workflow(vec![stage("a", &[]), stage("b", &["a"]), stage("c", &["b"])]);

        assert_eq!(decide(&workflow, "a"), Decision::Run);
        assert_eq!(decide(&workflow, "b"), Decision::Wait);

        workflow.set("a", State::Done, None);

        assert_eq!(decide(&workflow, "b"), Decision::Run);

        workflow.set("b", State::Failed, None);

        assert_eq!(decide(&workflow, "c"), Decision::Skip);

        workflow.set("c", State::Skipped, None);

        assert_eq!((workflow.finished(), workflow.status()), (true, "failed"));
    }

    #[test]
    fn conditions_look_at_the_result_of_earlier_stages() {
        let clean = NewStage {
            when: When::Always,
            ..stage("clean", &["b"])
        };
        let alert = NewStage {
            when: When::Failure,
            ..stage("alert", &["b"])
        };
        let never = NewStage {
            when: When::Never,
            ..stage("never", &["a"])
        };
        let mut workflow = workflow(vec![stage("a", &[]), stage("b", &["a"]), clean, alert, never]);

        assert_eq!(decide(&workflow, "never"), Decision::Skip);

        workflow.set("a", State::Failed, None);
        workflow.set("b", State::Skipped, None);

        assert_eq!(decide(&workflow, "clean"), Decision::Run);
        assert_eq!(decide(&workflow, "alert"), Decision::Run);

        workflow.set("a", State::Done, None);
        workflow.set("b", State::Done, None);

        assert_eq!(decide(&workflow, "alert"), Decision::Skip);
    }

    #[test]
    fn an_optional_stage_may_fail() {
        let lint = NewStage {
            optional: true,
            ..stage("lint", &[])
        };
        let mut workflow = workflow(vec![lint, stage("build", &["lint"])]);

        workflow.set("lint", State::Failed, None);

        assert_eq!(decide(&workflow, "build"), Decision::Run);

        workflow.set("build", State::Done, None);

        assert_eq!(workflow.status(), "done");
    }

    #[test]
    fn later_stages_read_outputs_and_results() {
        let build = NewStage {
            groups: vec!["all".into(), "build".into()],
            reports: true,
            ..stage("build", &[])
        };
        let deploy = NewStage {
            shards: 2,
            runs_on: vec!["linux".into()],
            image: Some("alpine".into()),
            ..stage("deploy", &["build"])
        };
        let mut workflow = workflow(vec![build.clone(), deploy.clone()]);

        let report = Report::read(
            b"hello\n::synapse-output::path::QzpceA==\r\n::synapse-output::bad name::YQ==\n::synapse-output::odd::%\n",
        );

        assert_eq!(report.outputs, [("path".to_string(), "C:\\x".to_string())]);
        assert_eq!(workflow.take(&build, report), Ok(false));

        workflow.set("build", State::Done, None);

        let tasks = workflow.tasks("wf-7", &deploy);
        let variables = &tasks[1].env;

        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].job_id, "wf-7-deploy");
        assert_eq!(tasks[0].runs_on, ["docker", "linux"]);
        assert_eq!(variables["SYNAPSE_OUTPUT_build_path"], "C:\u{1}x");
        assert_eq!(variables["SYNAPSE_RESULT_build"], "success");
        assert_eq!((variables["SYNAPSE_NEEDS"].as_str(), variables["SYNAPSE_RUN"].as_str()), ("success", "7"));
        assert_eq!((variables["SYNAPSE_SHARD"].as_str(), variables["SYNAPSE_SHARDS"].as_str()), ("2", "2"));
    }

    #[test]
    fn outputs_have_a_limit() {
        let build = NewStage {
            groups: vec!["build".into()],
            ..stage("build", &[])
        };
        let mut workflow = workflow(vec![build.clone()]);

        let report = Report {
            outputs: vec![("big".into(), "x".repeat(MAX_OUTPUTS))],
            skipped: false,
        };

        assert!(workflow.take(&build, report).is_err());
    }

    #[test]
    fn a_stage_can_say_that_it_was_skipped() {
        assert!(Report::read(b"::synapse-skipped::\n").skipped);
        assert!(!Report::read(b"echo ::synapse-skipped::\n").skipped);
    }

    #[test]
    fn a_saved_workflow_goes_on_where_it_stopped() {
        let mut before = workflow(vec![stage("a", &[]), stage("b", &["a"])]);

        before.set("a", State::Done, None);

        let after = Workflow::restore(&before.text(), &before.progress(), before.created, before.changed).unwrap();

        assert_eq!((after.state("a"), decide(&after, "b")), (State::Done, Decision::Run));
        assert!(!after.finished());
    }

    #[test]
    fn a_workflow_that_cannot_run_is_refused() {
        let refused = |stages| {
            check(&NewWorkflow {
                stages,
                ..NewWorkflow::default()
            })
            .unwrap_err()
        };

        assert!(refused(vec![]).contains("no stages"));
        assert!(refused(vec![stage("a b", &[])]).contains("may only use"));
        assert!(refused(vec![stage("a", &[]), stage("a", &[])]).contains("two stages"));
        assert!(refused(vec![stage("a", &["b"])]).contains("unknown stage b"));
        assert!(refused(vec![stage("a", &["b"]), stage("b", &["a"])]).contains("cycle"));
        assert!(refused(vec![NewStage {
            shards: 0,
            ..stage("a", &[])
        }])
        .contains("shards"));
        assert!(refused(vec![NewStage {
            shell: Some("fish".into()),
            ..stage("a", &[])
        }])
        .contains("shell"));
        assert!(refused(vec![NewStage {
            command: " ".into(),
            ..stage("a", &[])
        }])
        .contains("no command"));
    }
}
