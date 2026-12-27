use serde::Serialize;

use crate::json::{Json, Object};
use crate::yaml;

macro_rules! line {
    () => {
        r"(?:^|[\n\r\x{2028}\x{2029}])"
    };
}

pattern!(BLOCK_COMMENT, r"(?s)/\*.*?\*/");
pattern!(LINE_COMMENT, "(", line!(), ")", space!(), r"*(?://|#!)[^\n\r\x{2028}\x{2029}]*");
pattern!(PIPELINE, line!(), space!(), r"*pipeline", space!(), r"*\{");
pattern!(NODE, line!(), space!(), r"*node(?-u:\b)[^:\n]*\{");
pattern!(LIBRARY, line!(), space!(), r"*@Library(?-u:\b)");
pattern!(BROKEN_GITHUB, line!(), space!(), r"*(?:-", space!(), r"+)?uses:|", line!(), r"on:|\$\{\{");
pattern!(GITHUB_RUNNER, r"^(?:ubuntu|windows|macos)-|\$\{\{");

const NATIVE_ONLY: [&str; 5] = ["image", "shell", "memory", "shards", "timeout-secs"];
const GITHUB_ROOT: [&str; 7] = ["on", "name", "run-name", "permissions", "env", "defaults", "concurrency"];
const GITHUB_STEP: [&str; 8] = ["uses", "with", "env", "if", "id", "name", "working-directory", "shell"];

const GITHUB_JOB: [&str; 11] =
    ["uses", "strategy", "container", "services", "env", "if", "outputs", "permissions", "defaults", "timeout-minutes", "name"];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Synapse,
    Github,
    Jenkins,
}

pub fn detect(text: &str) -> Format {
    let code = BLOCK_COMMENT.replace_all(text, "");
    let code = LINE_COMMENT.replace_all(&code, "$1");

    if PIPELINE.is_match(&code) || NODE.is_match(&code) || LIBRARY.is_match(&code) {
        return Format::Jenkins;
    }

    let foreign = match yaml::parse(text) {
        Ok(document) => is_github(&document),
        Err(_) => BROKEN_GITHUB.is_match(text),
    };

    if foreign {
        Format::Github
    } else {
        Format::Synapse
    }
}

fn is_github(document: &Json) -> bool {
    let Json::Object(document) = document else {
        return false;
    };

    has(document, &GITHUB_ROOT)
        || match document.get("jobs") {
            Some(Json::Object(jobs)) => jobs.values().any(is_github_job),
            Some(Json::Array(jobs)) => jobs.iter().any(is_github_job),
            _ => false,
        }
}

fn is_github_job(job: &Json) -> bool {
    let Json::Object(job) = job else {
        return false;
    };

    has(job, &GITHUB_JOB) || has_github_step(job) || (!has(job, &NATIVE_ONLY) && has_github_runner(job))
}

fn has(object: &Object, names: &[&str]) -> bool {
    names.iter().any(|name| object.contains(name))
}

fn has_github_step(job: &Object) -> bool {
    let Some(Json::Array(steps)) = job.get("steps") else {
        return false;
    };

    steps.iter().any(|step| matches!(step, Json::Object(step) if has(step, &GITHUB_STEP)))
}

fn has_github_runner(job: &Object) -> bool {
    let is_hosted = |label: &Json| GITHUB_RUNNER.is_match(&label.coerced());

    match job.get("runs-on") {
        None => false,
        Some(Json::Array(labels)) => labels.iter().any(is_hosted),
        Some(label) => is_hosted(label),
    }
}
