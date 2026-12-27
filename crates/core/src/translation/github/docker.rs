use super::inputs::settings;
use super::translator::Translator;
use super::types::{merged, Build, Step};
use super::uses::Action;
use super::values::{arguments, known, many};
use super::variables::variables;
use crate::translation::expression::template;
use crate::translation::json::Json;
use crate::translation::script::container_image;
use crate::translation::shell::{quote, Value, Values};
use crate::translation::unsupported::{refuse, Result};

const PASSED: [&str; 22] = [
    "CI",
    "GITHUB_ACTIONS",
    "GITHUB_REPOSITORY",
    "GITHUB_REPOSITORY_OWNER",
    "GITHUB_REF",
    "GITHUB_REF_NAME",
    "GITHUB_SHA",
    "GITHUB_EVENT_NAME",
    "GITHUB_SERVER_URL",
    "GITHUB_API_URL",
    "GITHUB_RUN_ID",
    "GITHUB_JOB",
    "GITHUB_WORKFLOW",
    "GITHUB_WORKSPACE=/github/workspace",
    "GITHUB_STEP_SUMMARY=/github/file_commands/summary",
    "GITHUB_EVENT_PATH=/github/file_commands/event",
    "RUNNER_TEMP=/github/runner_temp",
    "RUNNER_OS=Linux",
    "GITHUB_ENV=/github/file_commands/env",
    "GITHUB_PATH=/github/file_commands/path",
    "GITHUB_OUTPUT=/github/file_commands/output",
    "GITHUB_STATE=/github/file_commands/state",
];

pub struct Container<'a> {
    pub image: &'a str,
    pub env: Values,
    pub options: Vec<String>,
    pub args: Vec<String>,
    pub download: bool,
}

pub fn docker_action(translator: &mut Translator, step: &Step, build: &mut Build, action: &Action) -> Result<()> {
    let Action {
        given,
        runs,
        directory,
        base,
        fetch,
        inner,
        ..
    } = action;

    build.count += 1;

    let image = runs.get("image").map(Json::string).unwrap_or_default();
    let remote = image.strip_prefix("docker://");
    let file = image.strip_prefix("./").unwrap_or(&image);
    let tag = tag(directory, build.count);
    let args = arguments_of(step, action)?;
    let own = variables(runs.get("env"), inner, step.functions)?;
    let mut options: Vec<String> = settings(action).iter().map(|item| format!("-e {item}")).collect();

    let entry = given
        .get("entrypoint")
        .filter(|entry| !entry.is_null())
        .cloned()
        .or_else(|| runs.get("entrypoint").cloned().map(Value::Json));

    if let Some(entry) = entry.filter(Value::truthy) {
        options.push(format!("--entrypoint {}", entry.word()));
    }

    let mut lines = vec![format!("{fetch} || sy_rc=$?")];

    if remote.is_none() {
        let context = file.rfind('/').map_or_else(|| base.clone(), |end| format!("{base}/{}", quote(&file[..end])));

        lines.push(format!("[ \"$sy_rc\" != 0 ] || docker build -q -t {tag} -f {base}/{} {context} || sy_rc=$?", quote(file)));
    }

    let env = merged(&step.environment(), &own);
    let container = Container {
        image: remote.unwrap_or(&tag),
        env,
        options,
        args,
        download: remote.is_some(),
    };

    lines.extend(docker_run(translator, build, container)?);
    step.settle(build, lines);
    build.open.set(true);

    Ok(())
}

fn tag(directory: &str, number: usize) -> String {
    let directory = if directory.is_empty() { "local".to_string() } else { directory.to_lowercase() };
    let mut tag = String::new();
    let mut replaced = false;

    for letter in format!("synapse-action-{directory}-{number}").chars() {
        let allowed = letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '-';

        if allowed || !replaced {
            tag.push(if allowed { letter } else { '-' });
        }

        replaced = !allowed;
    }

    tag
}

fn arguments_of(step: &Step, action: &Action) -> Result<Vec<String>> {
    if let Some(args) = action.given.get("args") {
        return arguments(&known(args.clone(), "args")?.string(), &step.contexts.budget);
    }

    many(action.runs.get("args")).iter().map(|item| Ok(template(item, &action.inner, step.functions)?.word())).collect()
}

pub fn docker_run(translator: &mut Translator, build: &mut Build, container: Container) -> Result<Vec<String>> {
    if build.image {
        return refuse("an action that runs in Docker cannot start inside a job with a container");
    }

    build.docker = true;

    if container.download {
        translator.sources.insert(container_image(container.image));
    }

    let mut words: Vec<String> = PASSED.iter().map(|name| format!("-e {name}")).collect();

    words.extend(container.env.iter().map(|(name, value)| format!("-e {}{}", quote(&format!("{name}=")), value.word())));
    words.extend(container.options);
    words.push(quote(container.image));
    words.extend(container.args);

    Ok(vec!["if [ \"$sy_rc\" = 0 ]; then".into(), format!("( sy_docker {} ) || sy_rc=$?", words.join(" ")), "fi".into()])
}
