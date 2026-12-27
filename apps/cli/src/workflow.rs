use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use synapse_protocol::{Client, LimitsSpec, NewTask, NodeInfo, TaskInfo, MAX_RETRIES, SHELLS};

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
    needs: Labels,
    #[serde(default = "default_timeout")]
    timeout_secs: u64,
    image: Option<String>,
    shell: Option<String>,
    memory: Option<String>,
    #[serde(default = "default_shards")]
    shards: u32,
    #[serde(default)]
    retries: u32,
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

        if let Some(shell) = &job.shell {
            if !SHELLS.contains(&shell.as_str()) {
                bail!("job {name}: unknown shell {shell:?}, use one of {SHELLS:?}");
            }

            if job.image.is_some() {
                bail!("job {name}: a job with image always runs in sh");
            }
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

fn can_run(node: &NodeInfo, labels: &[String]) -> bool {
    node.shell
        && (node.state == "online" || node.state == "busy")
        && labels.iter().all(|label| node.labels.contains(label))
}

pub fn run(client: &Client, path: &Path) -> Result<()> {
    let workflow = parse(&fs::read_to_string(path)?)?;
    let nodes = client.nodes()?;

    for (name, job) in &workflow.jobs {
        let labels = job.labels();

        let memory = job.memory_mb()?;

        if !nodes.iter().any(|node| can_run(node, &labels) && node.memory_mb >= memory) {
            bail!("job {name}: no online agent with --allow-shell, labels {labels:?} and {memory} MB");
        }
    }

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let mut running: BTreeMap<String, String> = BTreeMap::new();
    let mut finished: BTreeMap<String, bool> = BTreeMap::new();

    while finished.len() < workflow.jobs.len() {
        for (name, job) in &workflow.jobs {
            if running.contains_key(name) || finished.contains_key(name) {
                continue;
            }

            let needs = job.needs.list();

            if needs.iter().any(|need| finished.get(need) == Some(&false)) {
                println!("=== {name}: skipped");
                finished.insert(name.clone(), false);
                continue;
            }

            if needs.iter().all(|need| finished.get(need) == Some(&true)) {
                let job_id = format!("wf-{stamp}-{name}");

                submit(client, &job_id, job)?;
                println!("=== {name}: queued");
                running.insert(name.clone(), job_id);
            }
        }

        thread::sleep(Duration::from_millis(500));

        let mut done = Vec::new();

        for (name, job_id) in &running {
            let info = client.job(job_id)?;

            if info.done + info.failed == info.total {
                if info.tasks.is_empty() {
                    bail!("the server lost job {name}");
                }

                for task in &info.tasks {
                    report(client, name, task)?;
                }

                done.push((name.clone(), info.failed == 0));
            }
        }

        for (name, success) in done {
            running.remove(&name);
            finished.insert(name, success);
        }
    }

    let failed = finished.values().filter(|success| !**success).count();

    if failed > 0 {
        bail!("{failed} of {} jobs did not succeed", finished.len());
    }

    println!("workflow succeeded: {} jobs", finished.len());

    Ok(())
}

fn submit(client: &Client, job_id: &str, job: &Job) -> Result<()> {
    let memory_mb = job.memory_mb()?;

    for shard in 1..=job.shards {
        let env = BTreeMap::from([
            ("SYNAPSE_SHARD".to_string(), shard.to_string()),
            ("SYNAPSE_SHARDS".to_string(), job.shards.to_string()),
        ]);

        let task = client.create_task(&NewTask {
            job_id: job_id.to_string(),
            module_sha: String::new(),
            args: Vec::new(),
            input_names: Vec::new(),
            limits: LimitsSpec {
                memory_mb,
                fuel: 0,
                timeout_secs: job.timeout_secs,
            },
            command: Some(job.script()),
            runs_on: job.labels(),
            image: job.image.clone(),
            shell: job.shell.clone(),
            env,
            wait_for_node: false,
            validate: false,
            retries: (job.retries > 0).then_some(job.retries),
        })?;

        client.ready(task.task_id)?;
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
        let workflow = parse("jobs:\n  a:\n    steps:\n      - run: echo 1\n      - run: |\n          echo 2\n          echo 3\n").unwrap();

        assert_eq!(workflow.jobs["a"].script(), "echo 1 && echo 2 && echo 3");
    }

    #[test]
    fn sends_cmd_jobs_to_windows() {
        let workflow = parse("jobs:\n  a:\n    shell: cmd\n    steps:\n      - run: dir\n").unwrap();

        assert_eq!(workflow.jobs["a"].labels(), ["windows"]);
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
    fn rejects_unknown_dependency() {
        assert!(parse("jobs:\n  a:\n    needs: b\n    steps:\n      - run: echo\n").is_err());
    }

    #[test]
    fn rejects_cycles() {
        let text = "jobs:\n  a:\n    needs: b\n    steps:\n      - run: echo\n  b:\n    needs: [a]\n    steps:\n      - run: echo\n";

        assert!(parse(text).is_err());
    }
}
