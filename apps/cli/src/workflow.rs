use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use synapse_protocol::translation::Level;
use synapse_protocol::workflow::{NewStage, NewWorkflow, StageInfo};
use synapse_protocol::{Client, Rejected, TaskInfo};
use synapse_translate::{translate, Files, Options};

const READ_TIME: Duration = Duration::from_secs(60);

/// What a GitHub Actions workflow or a Jenkinsfile needs beside its text.
#[derive(clap::Args)]
pub struct Pipeline {
    /// Repository of a GitHub Actions workflow or a Jenkinsfile, `owner/name` or a Git URL
    #[arg(long, default_value = "")]
    repository: String,

    /// Branch, tag or commit of the repository. The default is its main branch
    #[arg(long = "ref", default_value = "")]
    reference: String,

    /// Value of an input or a parameter of the pipeline, as NAME=VALUE
    #[arg(long = "input", value_parser = input)]
    inputs: Vec<(String, String)>,

    /// Run it without what is left out, and with the code of other people it downloads
    #[arg(long)]
    accept: bool,
}

fn input(text: &str) -> std::result::Result<(String, String), String> {
    let (name, value) = text.split_once('=').filter(|(name, _)| !name.is_empty()).ok_or("use NAME=VALUE")?;

    Ok((name.to_string(), value.to_string()))
}

/// The stages of a pipeline file, once nothing in it needs a decision.
fn stages(text: &str, pipeline: Pipeline) -> Result<Vec<NewStage>> {
    let files = Files::github();
    let until = Instant::now() + READ_TIME;

    let options = Options {
        repository: pipeline.repository,
        reference: pipeline.reference,
        inputs: pipeline.inputs.into_iter().collect(),
        read: &|repository, reference, path| files.read(repository, reference, path, until),
    };

    let translation = translate(text, &options);

    if let Some(problem) = translation.problem {
        bail!("invalid workflow: {problem}");
    }

    for note in &translation.notes {
        match note.level {
            Level::Gap => eprintln!("left out: {}", note.message),
            Level::Change => eprintln!("works differently: {}", note.message),
        }
    }

    for source in &translation.sources {
        eprintln!("downloads and runs on your nodes: {source}");
    }

    let left_out = translation.notes.iter().any(|note| note.level == Level::Gap);

    if (left_out || !translation.sources.is_empty()) && !pipeline.accept {
        bail!("pass --accept to run it without what is left out and with the code it downloads");
    }

    Ok(translation.stages)
}

fn too_old(error: anyhow::Error) -> anyhow::Error {
    let missing = error.downcast_ref::<Rejected>().is_some_and(|rejected| matches!(rejected.status.as_u16(), 404 | 405));

    if missing {
        return anyhow!("this server cannot run workflows: update it to the version of this command");
    }

    error
}

pub fn run(client: &Client, path: &Path, pipeline: Pipeline, detach: bool) -> Result<()> {
    let workflow = NewWorkflow {
        stages: stages(&fs::read_to_string(path)?, pipeline)?,
        ..NewWorkflow::default()
    };

    let id = client.create_workflow(&workflow).map_err(too_old)?.id;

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

    fn read(text: &str, accept: bool) -> Result<Vec<NewStage>> {
        let pipeline = Pipeline {
            repository: String::new(),
            reference: String::new(),
            inputs: Vec::new(),
            accept,
        };

        stages(text, pipeline)
    }

    #[test]
    fn asks_before_it_leaves_something_out() {
        let text =
            "on: push\njobs:\n  a:\n    runs-on: x\n    steps:\n      - run: ls\n      - uses: actions/upload-artifact@v4\n";

        assert!(read(text, false).unwrap_err().to_string().contains("--accept"));
        assert_eq!(read(text, true).unwrap().len(), 1);
        assert_eq!(read("jobs:\n  a:\n    steps:\n      - run: ls\n", false).unwrap()[0].command, "ls");
        assert!(read("jobs:\n  a:\n    needs: b\n    steps:\n      - run: ls\n", true).is_err());
    }

    #[test]
    fn reads_the_inputs() {
        assert_eq!(input("a=b=c"), Ok(("a".into(), "b=c".into())));
        assert!(input("a").is_err() && input("=b").is_err());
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
}
