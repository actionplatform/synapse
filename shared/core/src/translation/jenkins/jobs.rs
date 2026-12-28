use std::rc::Rc;

use indexmap::IndexSet;

use super::syntax::round;
use super::translator::Translator;
use super::types::{Context, Job, Workspace};
use crate::translation::builtins::git_url;
use crate::translation::plan::{tool_labels, Entry, Stage, When};
use crate::translation::script::{absolute, exportable};
use crate::translation::shell::{is_identifier, program, quote, size_of, Program};
use crate::translation::text::trim;
use crate::translation::unsupported::Result;

const JOB_WORK: usize = 1 << 14;
const NEED_WORK: usize = 64;

pub fn open_job(
    translator: &mut Translator,
    workspace: &Workspace,
    needs: &[String],
    label: &str,
    context: &Context,
    when: When,
) -> Result<usize> {
    let params: usize = translator.params.iter().map(|(name, value)| name.len() + value.size()).sum();
    let needed: usize = needs.iter().map(|need| need.len() + NEED_WORK).sum();

    translator.budget.spend(JOB_WORK + needed + params + size_of(&context.env))?;

    let options = translator.options;
    let agent = workspace.agent.clone().unwrap_or_default();
    let checkout = translator.checkout && workspace.agent.is_some();
    let mut body = Vec::new();

    translator.code |= checkout;

    if checkout && !trim(&options.repository).is_empty() {
        body.push("sy_begin 'Checkout'".to_string());
        body.push(format!("{} || sy_code=1", clone(&options.repository, &options.reference, true, "")));
    }

    let job = Job {
        name: translator.names.next(label),
        label: label.to_string(),
        needs: needs.to_vec(),
        when,
        env: Rc::clone(&context.env),
        body,
        scripts: Vec::new(),
        windows: agent.labels.iter().any(|label| label == "windows"),
        agent,
        stages: 0,
    };

    translator.jobs.push(job);

    Ok(translator.jobs.len() - 1)
}

pub fn clone(repository: &str, reference: &str, own: bool, directory: &str) -> String {
    format!(
        "sy_checkout {} {} {} 0 true {}",
        quote(&git_url(repository)),
        quote(reference),
        workspace_path(directory),
        u8::from(own)
    )
}

pub fn workspace_path(directory: &str) -> String {
    if absolute(directory) {
        quote(directory)
    } else if directory.is_empty() {
        "\"$WORKSPACE\"".to_string()
    } else {
        format!("\"$WORKSPACE\"/{}", quote(directory))
    }
}

fn preamble(translator: &Translator, job: &Job) -> Vec<String> {
    let options = translator.options;
    let reference = options.reference.strip_prefix("refs/heads/").unwrap_or(&options.reference);
    let url = if trim(&options.repository).is_empty() { String::new() } else { git_url(&options.repository) };

    let fixed = [
        ("CI", "true"),
        ("JENKINS_URL", ""),
        ("JOB_NAME", "synapse"),
        ("NODE_NAME", "synapse"),
        ("BRANCH_NAME", reference),
        ("GIT_BRANCH", reference),
        ("GIT_URL", &url),
        ("GIT_COMMIT", ""),
    ];

    let mut lines = vec![
        "export WORKSPACE=$GITHUB_WORKSPACE BUILD_NUMBER=${SYNAPSE_RUN-0} BUILD_ID=${SYNAPSE_RUN-0} BUILD_TAG=synapse-${SYNAPSE_RUN-0}".to_string(),
    ];

    let params = translator.params.iter().filter(|(name, _)| is_identifier(name));

    lines.extend(fixed.iter().map(|(name, value)| format!("export {name}={}", quote(value))));
    lines.extend(params.map(|(name, value)| format!("export {name}={}", quote(&value.string()))));
    lines.extend(exportable(&job.env));

    lines
}

pub fn job_entry(translator: &Translator, job: Job) -> Entry {
    let mut body = preamble(translator, &job);
    let Job {
        name,
        label,
        agent,
        needs,
        when,
        scripts,
        windows,
        stages,
        ..
    } = job;
    let image = agent.image;
    let mut labels: IndexSet<String> = agent.labels.into_iter().collect();

    body.extend(job.body);

    if image.is_empty() && windows {
        labels.insert("windows".into());
    } else if image.is_empty() {
        labels.extend(tool_labels(&scripts, &format!("Job \"{label}\""), &translator.notes).into_iter().map(String::from));
    }

    let seconds = round(translator.minutes * 60.0);

    let stage = Stage {
        shards: 1,
        memory_mb: 0,
        command: program(Program {
            directory: "work",
            image: !image.is_empty(),
            body,
            finish: Vec::new(),
        }),
        needs,
        runs_on: labels.into_iter().collect(),
        image,
        timeout_secs: seconds.is_finite().then_some(seconds.max(1.0) as u64),
        when,
        optional: None,
        label,
        summary: if stages > 1 { format!("{stages} stages") } else { "1 stage".into() },
        groups: Vec::new(),
        reports: None,
    };

    (name, stage)
}
