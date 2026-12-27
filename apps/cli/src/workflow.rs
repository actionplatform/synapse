use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use synapse_protocol::project::valid_cache;
use synapse_protocol::workflow::{NewStage, NewWorkflow, StageInfo};
use synapse_protocol::{cpu_millis, Client, Rejected, TaskInfo, MAX_RETRIES, SHELLS};

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Workflow {
    jobs: BTreeMap<String, Job>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Job {
    #[serde(default)]
    runs_on: Labels,
    #[serde(default)]
    requires: Labels,
    #[serde(default)]
    avoid: Labels,
    #[serde(default)]
    tolerates: Labels,
    #[serde(default)]
    needs: Labels,
    #[serde(default = "default_timeout")]
    timeout_secs: u64,
    image: Option<String>,
    shell: Option<String>,
    memory: Option<String>,
    #[serde(default)]
    cpu: f64,
    #[serde(default = "default_shards")]
    shards: u32,
    #[serde(default)]
    retries: u32,
    cache: Option<String>,
    #[serde(default)]
    artifacts: Labels,
    #[serde(default)]
    files_from: Labels,
    steps: Vec<Step>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Step {
    run: String,
}

#[derive(Deserialize, Debug, Default)]
#[serde(untagged)]
enum Labels {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}

impl Labels {
    fn list(&self) -> Vec<String> {
        match self {
            Labels::None => Vec::new(),
            Labels::One(label) => vec![label.clone()],
            Labels::Many(labels) => labels.clone(),
        }
    }
}

impl Job {
    fn script(&self) -> String {
        self.steps
            .iter()
            .flat_map(|step| step.run.lines())
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" && ")
    }

    fn memory_mb(&self) -> Result<u64> {
        let Some(text) = &self.memory else {
            return Ok(0);
        };

        let text = text.trim().to_ascii_lowercase();
        let (number, factor) = match text.strip_suffix('g') {
            Some(number) => (number, 1024),
            None => (text.strip_suffix('m').unwrap_or(&text), 1),
        };

        let value: u64 = number.parse().with_context(|| format!("bad memory {text:?}, use 512m or 8g"))?;

        Ok(value * factor)
    }

    fn labels(&self) -> Vec<String> {
        let mut labels = self.runs_on.list();

        if self.image.is_some() {
            labels.push("docker".into());
        }

        if self.shell.as_deref() == Some("cmd") {
            labels.push("windows".into());
        }

        labels
    }
}

fn default_timeout() -> u64 {
    3600
}

fn default_shards() -> u32 {
    1
}

fn parse(text: &str) -> Result<Workflow> {
    let workflow: Workflow = serde_yaml_ng::from_str(text).context("invalid workflow")?;

    if workflow.jobs.is_empty() {
        bail!("the workflow has no jobs");
    }

    for (name, job) in &workflow.jobs {
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            bail!("job name {name:?} may only use letters, digits, '-' and '_'");
        }

        if job.shards == 0 {
            bail!("job {name}: shards must be at least 1");
        }

        if job.retries > MAX_RETRIES {
            bail!("job {name}: at most {MAX_RETRIES} retries");
        }

        job.memory_mb()?;
        cpu_millis(job.cpu).with_context(|| format!("job {name}"))?;

        if let Some(shell) = &job.shell {
            if !SHELLS.contains(&shell.as_str()) {
                bail!("job {name}: unknown shell {shell:?}, use one of {SHELLS:?}");
            }

            if job.image.is_some() {
                bail!("job {name}: a job with image always runs in sh");
            }
        }

        if let Some(cache) = job.cache.as_ref().filter(|cache| !valid_cache(cache)) {
            bail!("job {name}: bad cache name {cache:?}");
        }

        if job.script().is_empty() {
            bail!("job {name} has no steps");
        }

        if let Some(missing) = job.needs.list().iter().find(|need| !workflow.jobs.contains_key(*need)) {
            bail!("job {name} needs unknown job {missing}");
        }
    }

    reject_cycles(&workflow)?;

    Ok(workflow)
}

fn reject_cycles(workflow: &Workflow) -> Result<()> {
    let mut resolved: BTreeSet<&str> = BTreeSet::new();

    while resolved.len() < workflow.jobs.len() {
        let next: Vec<&str> = workflow
            .jobs
            .iter()
            .filter(|(name, _)| !resolved.contains(name.as_str()))
            .filter(|(_, job)| job.needs.list().iter().all(|need| resolved.contains(need.as_str())))
            .map(|(name, _)| name.as_str())
            .collect();

        if next.is_empty() {
            bail!("the workflow has a dependency cycle");
        }

        resolved.extend(next);
    }

    Ok(())
}

fn stages(workflow: &Workflow) -> Result<NewWorkflow> {
    let stages = workflow
        .jobs
        .iter()
        .map(|(name, job)| {
            Ok(NewStage {
                name: name.clone(),
                needs: job.needs.list(),
                shards: job.shards,
                command: job.script(),
                runs_on: job.labels(),
                requires: job.requires.list(),
                avoid: job.avoid.list(),
                tolerates: job.tolerates.list(),
                image: job.image.clone(),
                shell: job.shell.clone(),
                memory_mb: job.memory_mb()?,
                cpu_millis: cpu_millis(job.cpu)?,
                timeout_secs: job.timeout_secs,
                retries: (job.retries > 0).then_some(job.retries),
                cache: job.cache.clone(),
                artifacts: job.artifacts.list(),
                files_from: job.files_from.list(),
                ..NewStage::default()
            })
        })
        .collect::<Result<_>>()?;

    Ok(NewWorkflow {
        stages,
        ..NewWorkflow::default()
    })
}

fn too_old(error: anyhow::Error) -> anyhow::Error {
    let missing = error.downcast_ref::<Rejected>().is_some_and(|rejected| matches!(rejected.status.as_u16(), 404 | 405));

    if missing {
        return anyhow!("this server cannot run workflows: update it to the version of this command");
    }

    error
}

pub fn run(client: &Client, path: &Path, detach: bool) -> Result<()> {
    let workflow = parse(&fs::read_to_string(path)?)?;
    let id = client.create_workflow(&stages(&workflow)?).map_err(too_old)?.id;

    println!("sent {id}");

    if detach {
        return Ok(());
    }

    println!("the server runs it even if you stop this command; `synapse cancel {id}` stops it");

    follow(client, &id)
}

/// Prints each change of the stages, and the logs of those that ended.
fn follow(client: &Client, id: &str) -> Result<()> {
    let mut seen: BTreeMap<String, (String, Option<String>)> = BTreeMap::new();

    let info = loop {
        let info = client.workflow(id)?;

        for stage in needs_first(&info.stages) {
            let now = (stage.state.clone(), stage.reason.clone());

            if stage.state == "waiting" && stage.reason.is_none() || seen.get(&stage.name) == Some(&now) {
                continue;
            }

            println!("=== {}: {}{}", stage.name, stage.state, reason(stage));

            if matches!(stage.state.as_str(), "done" | "failed") {
                if let Some(job) = &stage.job_id {
                    for task in &client.job(job)?.tasks {
                        report(client, &stage.name, task)?;
                    }
                }
            }

            seen.insert(stage.name.clone(), now);
        }

        if info.status != "running" {
            break info;
        }

        thread::sleep(Duration::from_millis(500));
    };

    if info.status != "done" {
        let bad = info.stages.iter().filter(|stage| stage.state != "done").count();

        bail!("workflow {}: {bad} of {} jobs did not succeed", info.status, info.stages.len());
    }

    println!("workflow succeeded: {} jobs", info.stages.len());

    Ok(())
}

fn needs_first(stages: &[StageInfo]) -> Vec<&StageInfo> {
    fn place<'a>(
        stage: &'a StageInfo,
        stages: &'a [StageInfo],
        placed: &mut BTreeSet<&'a str>,
        ordered: &mut Vec<&'a StageInfo>,
    ) {
        if !placed.insert(&stage.name) {
            return;
        }

        for need in stages.iter().filter(|other| stage.needs.contains(&other.name)) {
            place(need, stages, placed, ordered);
        }

        ordered.push(stage);
    }

    let mut placed = BTreeSet::new();
    let mut ordered = Vec::new();

    for stage in stages {
        place(stage, stages, &mut placed, &mut ordered);
    }

    ordered
}

fn reason(stage: &StageInfo) -> String {
    stage.reason.as_ref().map(|reason| format!(" ({reason})")).unwrap_or_default()
}

pub fn list(client: &Client) -> Result<()> {
    println!("{:<20} {:<10} {:>8}", "ID", "STATUS", "JOBS");

    for workflow in client.workflows().map_err(too_old)? {
        println!("{:<20} {:<10} {:>8}", workflow.id, workflow.status, format!("{}/{}", workflow.settled, workflow.stages));
    }

    Ok(())
}

pub fn show(client: &Client, id: &str) -> Result<()> {
    let info = client.workflow(id)?;

    println!("{} {}\n", info.id, info.status);
    println!("{:<24} {:<10} {:>8}  JOB", "STAGE", "STATE", "SHARDS");

    for stage in &info.stages {
        println!(
            "{:<24} {:<10} {:>8}  {}{}",
            stage.name,
            stage.state,
            format!("{}/{}", stage.shards_done, stage.shards),
            stage.job_id.as_deref().unwrap_or("-"),
            reason(stage)
        );
    }

    Ok(())
}

fn report(client: &Client, name: &str, task: &TaskInfo) -> Result<()> {
    println!(
        "=== {name}: {} on {} in {} ms",
        task.outcome.clone().unwrap_or_default(),
        task.agent.clone().unwrap_or_else(|| "-".into()),
        task.elapsed_ms.unwrap_or(0)
    );

    if task.outputs.iter().any(|output| output == "output.log") {
        let log = client.get_output(task.task_id, "output.log")?;
        println!("{}", String::from_utf8_lossy(&log).trim_end());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_steps_into_one_script() {
        let workflow =
            parse("jobs:\n  a:\n    steps:\n      - run: echo 1\n      - run: |\n          echo 2\n          echo 3\n").unwrap();

        assert_eq!(workflow.jobs["a"].script(), "echo 1 && echo 2 && echo 3");
    }

    #[test]
    fn sends_cmd_jobs_to_windows() {
        let workflow = parse("jobs:\n  a:\n    shell: cmd\n    steps:\n      - run: dir\n").unwrap();

        assert_eq!(workflow.jobs["a"].labels(), ["windows"]);
    }

    #[test]
    fn sends_every_job_as_a_stage() {
        let text = "jobs:\n  a:\n    image: alpine\n    memory: 1g\n    shards: 3\n    steps:\n      - run: ls\n  b:\n    needs: a\n    retries: 1\n    steps:\n      - run: pwd\n";
        let sent = stages(&parse(text).unwrap()).unwrap().stages;

        assert_eq!((sent[0].name.as_str(), sent[0].shards, sent[0].memory_mb, sent[0].retries), ("a", 3, 1024, None));
        assert_eq!(sent[0].runs_on, ["docker"]);
        assert_eq!(
            (sent[1].needs.as_slice(), sent[1].retries, sent[1].timeout_secs),
            (["a".to_string()].as_slice(), Some(1), 3600)
        );
    }

    #[test]
    fn reads_the_files_a_job_leaves_and_takes() {
        let text = "jobs:\n  a:\n    cache: rust\n    artifacts: dist/*\n    steps:\n      - run: ls\n  b:\n    needs: a\n    files-from: a\n    steps:\n      - run: ls\n";
        let sent = stages(&parse(text).unwrap()).unwrap().stages;

        assert_eq!((sent[0].artifacts.as_slice(), sent[0].cache.as_deref()), (["dist/*".to_string()].as_slice(), Some("rust")));
        assert_eq!(sent[1].files_from, ["a"]);
        assert!(parse("jobs:\n  a:\n    cache: ../x\n    steps:\n      - run: ls\n").is_err());
    }

    #[test]
    fn rejects_a_shell_it_cannot_run() {
        assert!(parse("jobs:\n  a:\n    shell: fish\n    steps:\n      - run: ls\n").is_err());
        assert!(parse("jobs:\n  a:\n    shell: cmd\n    image: alpine\n    steps:\n      - run: ls\n").is_err());
    }

    #[test]
    fn reads_the_retries_of_a_job() {
        let workflow = parse("jobs:\n  a:\n    retries: 2\n    steps:\n      - run: ls\n").unwrap();

        assert_eq!(workflow.jobs["a"].retries, 2);
        assert!(parse("jobs:\n  a:\n    retries: 11\n    steps:\n      - run: ls\n").is_err());
    }

    #[test]
    fn reads_the_cpus_of_a_job() {
        let text = |cpu: &str| format!("jobs:\n  a:\n    cpu: {cpu}\n    steps:\n      - run: ls\n");

        assert_eq!(stages(&parse(&text("1.5")).unwrap()).unwrap().stages[0].cpu_millis, 1500);
        assert!(parse(&text("-1")).is_err());
        assert!(parse(&text(".nan")).is_err());
    }

    #[test]
    fn reads_the_tools_a_job_requires() {
        let text = "jobs:\n  a:\n    requires: [go, git]\n    steps:\n      - run: go test\n";
        let sent = stages(&parse(text).unwrap()).unwrap().stages;

        assert_eq!(sent[0].requires, ["go", "git"]);
    }

    #[test]
    fn reads_the_nodes_a_job_avoids_and_tolerates() {
        let text = "jobs:\n  a:\n    avoid: [on-battery, node:old]\n    tolerates: gpu\n    steps:\n      - run: ls\n";
        let sent = stages(&parse(text).unwrap()).unwrap().stages;

        assert_eq!((sent[0].avoid.len(), sent[0].tolerates.as_slice()), (2, ["gpu".to_string()].as_slice()));
    }

    #[test]
    fn prints_a_job_after_the_jobs_it_needs() {
        let stage = |name: &str, needs: &[&str]| StageInfo {
            name: name.into(),
            needs: needs.iter().map(|need| need.to_string()).collect(),
            label: None,
            summary: String::new(),
            runs_on: Vec::new(),
            image: None,
            shards: 1,
            state: "done".into(),
            reason: None,
            job_id: None,
            shards_done: 1,
            shards_failed: 0,
        };
        let stages =
            [stage("after", &["shard"]), stage("last", &["after", "shard"]), stage("shard", &["start"]), stage("start", &[])];
        let names: Vec<&str> = needs_first(&stages).iter().map(|stage| stage.name.as_str()).collect();

        assert_eq!(names, ["start", "shard", "after", "last"]);
    }

    #[test]
    fn rejects_unknown_dependency() {
        assert!(parse("jobs:\n  a:\n    needs: b\n    steps:\n      - run: echo\n").is_err());
    }

    #[test]
    fn rejects_cycles() {
        let text =
            "jobs:\n  a:\n    needs: b\n    steps:\n      - run: echo\n  b:\n    needs: [a]\n    steps:\n      - run: echo\n";

        assert!(parse(text).is_err());
    }
}
