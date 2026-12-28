use std::collections::HashSet;

use super::composite::run_composite;
use super::docker::{docker_action, docker_run, Container};
use super::files::read_action;
use super::javascript::run_javascript;
use super::translator::{Translator, MAX_DEPTH};
use super::types::{Build, Doc, Source, Step};
use super::values::{arguments, evaluated, known, record};
use super::variables::variables;
use crate::translation::builtins::{builtin, Job};
use crate::translation::expression::{Contexts, Lookup};
use crate::translation::json::{parse_number, Json};
use crate::translation::shell::{quote, Value, Values};
use crate::translation::text::is_word;
use crate::translation::unsupported::{refuse, Result};

pattern!(REMOTE, r"^([0-9A-Za-z_.-]+/[0-9A-Za-z_.-]+)((?:/[^@]+)?)@([^\n\r\x{2028}\x{2029}]+)$");
pattern!(NODE, r"^node([0-9]+)$");

pub struct Action {
    pub local: bool,
    pub source: Source,
    pub given: Values,
    pub values: Values,
    pub runs: Doc,
    pub metadata: Doc,
    pub directory: String,
    pub base: String,
    pub fetch: String,
    pub inner: Contexts,
}

pub fn run_uses(translator: &mut Translator, step: &Step, build: &mut Build) -> Result<()> {
    let uses = step.raw.get("uses").map(Json::string).unwrap_or_default();

    let given: Values = variables(step.raw.get("with"), &step.contexts, step.functions)?
        .into_iter()
        .map(|(name, value)| (name.to_lowercase(), value))
        .collect();

    if let Some(image) = uses.strip_prefix("docker://") {
        return run_image(translator, step, build, image, &given);
    }

    let local = uses.starts_with("./");
    let remote = REMOTE.captures(&uses).filter(|_| !local);

    let (source, path, known_action) = match &remote {
        Some(found) => {
            let source = Source {
                repository: found[1].to_string(),
                reference: found[3].to_string(),
            };
            let path = found[2].strip_prefix('/').unwrap_or_default().to_string();

            (source, path, builtin(&format!("{}{}", &found[1], &found[2]).to_lowercase()))
        }
        None if local => (translator.root.clone(), uses[2..].trim_end_matches('/').to_string(), None),
        None => return refuse(format!("cannot read the action \"{uses}\"")),
    };

    translator.checkout |= local || (uses.starts_with("actions/checkout@") && checks_out_root(translator, &given));

    if let Some(builtin) = known_action {
        let empty = |value: &Value| {
            matches!(value, Value::Json(Json::Null)) || matches!(value, Value::Json(Json::String(text)) if text.is_empty())
        };
        let filled: Values = given.into_iter().filter(|(_, value)| !empty(value)).collect();
        let Source {
            repository,
            reference,
        } = &translator.root;
        let line = builtin(
            &filled,
            &Job {
                repository,
                reference,
                notes: &translator.notes,
            },
        )?;

        step.settle(build, vec![format!("{line} || sy_rc=$?")]);

        return Ok(());
    }

    if step.scope.depth >= MAX_DEPTH {
        return refuse("the actions are nested too deep");
    }

    let action = load_action(translator, step, local, source, &path, given)?;
    let using = action.runs.get("using").map(Json::string).unwrap_or_default().to_lowercase();

    if !local {
        translator.sources.insert(uses.clone());
    }

    if using == "composite" {
        return run_composite(translator, step, build, &action, if local { &path } else { &uses });
    }

    if let Some(version) = NODE.captures(&using) {
        return run_javascript(translator, step, build, &action, parse_number(&version[1]).max(20.0));
    }

    if using == "docker" {
        return docker_action(translator, step, build, &action);
    }

    build.count += 1;

    refuse(format!("actions that run with \"{using}\" are not supported"))
}

fn run_image(translator: &mut Translator, step: &Step, build: &mut Build, image: &str, given: &Values) -> Result<()> {
    let args = match given.get("args").filter(|args| !args.is_null()) {
        Some(args) => arguments(&known(args.clone(), "args")?.string(), &step.contexts.budget)?,
        None => Vec::new(),
    };

    let entry = given.get("entrypoint").filter(|entry| entry.truthy());
    let options = entry.map(|entry| format!("--entrypoint {}", entry.word())).into_iter().collect();
    let lines = docker_run(
        translator,
        build,
        Container {
            image,
            env: step.environment(),
            options,
            args,
            download: true,
        },
    )?;

    step.settle(build, lines);
    build.open.set(true);

    Ok(())
}

fn checks_out_root(translator: &Translator, given: &Values) -> bool {
    match given.get("repository") {
        None | Some(Value::Json(Json::Null)) => true,
        Some(Value::Json(Json::String(name))) => name.is_empty() || *name == translator.root.repository,
        Some(_) => false,
    }
}

fn folder(source: &Source) -> String {
    let mut name = String::new();
    let mut replaced = false;

    for letter in format!("{}-{}", source.repository, source.reference).chars() {
        let allowed = is_word(letter) || matches!(letter, '.' | '-');

        if allowed || !replaced {
            name.push(if allowed { letter } else { '-' });
        }

        replaced = !allowed;
    }

    name.truncate(70);

    name
}

fn load_action(
    translator: &mut Translator,
    step: &Step,
    local: bool,
    source: Source,
    path: &str,
    given: Values,
) -> Result<Action> {
    let metadata = read_action(translator, &source, path)?;
    let runs = record(metadata.get("runs"));
    let mut values = Values::new();

    for (item, spec) in record(metadata.get("inputs")).iter() {
        let value = match given.get(&item.to_lowercase()).filter(|value| !value.is_null()) {
            Some(value) => value.clone(),
            None => evaluated(record(Some(spec)).get("default"), &step.contexts, step.functions)?,
        };

        let value = match value {
            Value::Json(value) => value.string().into(),
            value => value,
        };

        values.insert(item.clone(), value);
    }

    let names: HashSet<String> = values.keys().map(|name| name.to_lowercase()).collect();

    for item in given.keys() {
        let expected = item == "args" || item == "entrypoint" || names.contains(item);

        if !expected {
            translator.notes.change(format!("{}: the action has no input \"{item}\"", step.place));
        }
    }

    let directory = if local { String::new() } else { folder(&source) };
    let root = if local { "\"$GITHUB_WORKSPACE\"".to_string() } else { format!("\"$sy_root\"/a/{}", quote(&directory)) };
    let base = if path.is_empty() { root } else { format!("{root}/{}", quote(path)) };

    let fetch = if local {
        ":".to_string()
    } else {
        format!("sy_action {} {} {}", quote(&source.repository), quote(&source.reference), quote(&directory))
    };

    let mut inner = step.contexts.clone();

    inner.insert("inputs", Lookup::values(values.clone()).into());

    Ok(Action {
        local,
        source,
        given,
        values,
        runs,
        metadata,
        directory,
        base,
        fetch,
        inner,
    })
}
