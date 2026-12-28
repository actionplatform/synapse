use std::cell::Cell;
use std::rc::Rc;

use super::condition::{gate, Gate, NONE};
use super::container::{runner_labels, service_line};
use super::contexts::{job_status, runner_context, Origin};
use super::steps::run_steps;
use super::translator::Translator;
use super::types::{Build, Defaults, Doc, Group, Scope, Source, Steps, Target};
use super::values::{evaluated, flag, key, known, many, record, results, text};
use super::variables::{export_named, variables};
use crate::translation::expression::{template, Contexts, Lookup};
use crate::translation::json::{Json, Object};
use crate::translation::plan::{tool_labels, Stage, When};
use crate::translation::script::container_image;
use crate::translation::shell::{is_identifier, program, quote, Dynamic, Program, Value, Values};
use crate::translation::unsupported::{refuse, Failure, Result};

pattern!(REPOSITORY_NAME, r"^[0-9A-Za-z_.-]+/([0-9A-Za-z_.-]+)$");

pub fn build_job(translator: &mut Translator, target: &Target, doc: &Doc, group: &mut Group) -> Result<()> {
    let Target {
        job,
        id,
        label,
        contexts,
        flow,
        needs,
        ..
    } = target;
    let place = format!("Job \"{}{id}\"", flow.label);
    let Gate { when: own, test } = gate(job.get("if"), contexts, needs)?;

    let when =
        if flow.when == When::Never || (many(job.get("needs")).is_empty() && own == When::Success) { flow.when } else { own };

    let stage = translator.names.next(&target.stage());
    let groups = target.groups(group);

    group.outputs = published(&group.key);

    if when == When::Never {
        translator.idle(&stage, label, "Its condition is false", needs, groups);
        group.stages.push(stage);

        return Ok(());
    }

    let mut labels = runner_labels(translator, &wanted_runner(job, contexts)?, &place);
    let container = container_of(job);
    let image = known(evaluated(container.get("image"), contexts, NONE)?, "the container image")?.string();
    let services = record(job.get("services"));

    for option in ["credentials", "ports", "volumes", "options"] {
        if container.contains(option) {
            translator.notes.change(format!("{place}: \"container.{option}\" has no effect"));
        }
    }

    if !image.is_empty() {
        labels.clear();
        translator.sources.insert(container_image(&image));

        if !services.is_empty() {
            return refuse("services beside a job that runs in a container are not supported");
        }
    }

    let mut env = Values::new();
    let mut inside = contexts.clone();

    inside.insert("env", Lookup::values(env.clone()).into());
    inside.insert("runner", runner_context(&labels, !image.is_empty()).into());
    inside.insert("job", job_status().into());

    for values in [doc.get("env"), container.get("env"), job.get("env")] {
        env.extend(variables(values, &inside, NONE)?);
        inside.insert("env", Lookup::values(env.clone()).into());
    }

    let list = steps_of(job)?;
    let mut body = preamble(translator, target, &place);

    if !test.is_empty() {
        body.push(format!(
            "{{ {test}; }} || {{ echo 'The condition of the job is false'; echo '::synapse-skipped::'; exit 0; }}"
        ));
    }

    body.extend(export_named(translator, &env, &place));

    let names: Vec<&str> = env.keys().map(String::as_str).filter(|name| is_identifier(name)).collect();

    body.push(format!("sy_names={}", quote(&names.join(" "))));

    for (name, raw) in services.iter() {
        body.extend(service_line(translator, name, raw, &inside)?);
    }

    let mut build = Build {
        contexts: inside.clone(),
        env,
        open: Rc::new(Cell::new(false)),
        image: !image.is_empty(),
        windows: labels.contains("windows"),
        body,
        posts: Vec::new(),
        scripts: Vec::new(),
        count: 0,
        docker: !services.is_empty(),
    };

    let scope = Scope {
        id: String::new(),
        label: place.clone(),
        inputs: flow.inputs.clone(),
        steps: Steps::default(),
        env: Values::new(),
        action: "".into(),
        source: Source::default(),
        defaults: defaults_of(doc, job),
        depth: 0,
    };

    run_steps(translator, &list, &scope, &mut build)?;

    let mut finish = Vec::new();

    for (name, value) in record(job.get("outputs")).iter() {
        let mut contexts = inside.clone();

        contexts.insert("steps", results(&scope.steps).into());
        finish.push(format!("sy_publish {} {}", key(name), evaluated(Some(value), &contexts, NONE)?.word()));
    }

    if image.is_empty() && !build.windows {
        labels.extend(tool_labels(&build.scripts, &place, &translator.notes).into_iter().map(String::from));
    }

    if build.docker {
        labels.insert("docker".into());
    }

    let timeout_secs = timeout(job, contexts)?;
    let title = title(target, &inside)?;
    let origin = Origin::new(&translator.root);
    let directory = REPOSITORY_NAME.captures(&origin.repository).map_or_else(|| "work".to_string(), |found| found[1].to_string());

    group.stages.push(stage.clone());
    build.body.append(&mut build.posts);

    let reports = !finish.is_empty() || !test.is_empty();
    let command = program(Program {
        directory: &directory,
        image: build.image,
        body: build.body,
        finish,
    });
    let optional = known(evaluated(job.some("continue-on-error"), contexts, NONE)?, "continue-on-error")?;

    let stage_of = Stage {
        shards: 1,
        memory_mb: 0,
        command,
        needs: needs.to_vec(),
        runs_on: labels.into_iter().collect(),
        image,
        timeout_secs: Some(timeout_secs),
        when,
        optional: Some(flag(&optional)),
        label: title,
        summary: format!("{} {}", list.len(), if list.len() == 1 { "step" } else { "steps" }),
        groups,
        reports: Some(reports),
    };

    translator.stages.push((stage, stage_of));

    Ok(())
}

fn published(group: &str) -> Lookup {
    let group = group.to_string();

    Lookup::new(move |output| Ok(Dynamic::new(format!("\"$(sy_text \"${{SYNAPSE_OUTPUT_{group}_{}-}}\")\"", key(output))).into()))
}

fn wanted_runner(job: &Doc, contexts: &Contexts) -> Result<Json> {
    let resolve = |place: Option<&Json>| known(evaluated(place, contexts, NONE)?, "runs-on");

    match job.get("runs-on") {
        Some(Json::Array(places)) => Ok(places.iter().map(|place| resolve(Some(place))).collect::<Result<Vec<_>>>()?.into()),
        place => resolve(place),
    }
}

fn container_of(job: &Doc) -> Doc {
    match job.get("container") {
        container @ (None | Some(Json::Null | Json::Array(_) | Json::Object(_))) => record(container),
        Some(image) => Rc::new([("image", image.clone())].into_iter().collect()),
    }
}

fn steps_of(job: &Doc) -> Result<Vec<Doc>> {
    match job.get("steps") {
        Some(Json::Array(steps)) if !steps.is_empty() => Ok(steps.iter().map(|step| record(Some(step))).collect()),
        Some(Json::String(text)) if !text.is_empty() => {
            Err(Failure::broken("list.entries is not a function or its return value is not iterable"))
        }
        _ => refuse("it has no steps"),
    }
}

fn defaults_of(doc: &Doc, job: &Doc) -> Defaults {
    let run = |doc: &Doc| record(record(doc.get("defaults")).get("run"));
    let (shared, own) = (run(doc), run(job));
    let find = |name: &str| text(own.get(name).or_else(|| shared.get(name)));

    Defaults {
        shell: find("shell"),
        directory: find("working-directory"),
    }
}

fn timeout(job: &Doc, contexts: &Contexts) -> Result<u64> {
    let minutes = match job.some("timeout-minutes") {
        None => 360.0,
        minutes => known(evaluated(minutes, contexts, NONE)?, "timeout-minutes")?.number(),
    };

    let minutes = if minutes > 0.0 { minutes } else { 360.0 };

    Ok((minutes * 60.0 + 0.5).floor() as u64)
}

fn title(target: &Target, inside: &Contexts) -> Result<String> {
    let Some(Json::String(name)) = target.job.get("name") else {
        return Ok(target.label.clone());
    };

    let Value::Json(title) = template(name, inside, NONE)? else {
        return Ok(target.label.clone());
    };

    let flow = &target.flow.label;
    let shown = target.suffix.is_empty() || name.contains("matrix.");
    let values = if shown { "" } else { &target.label[flow.len() + target.id.len()..] };

    Ok(format!("{flow}{}{values}", title.string()))
}

fn preamble(translator: &Translator, target: &Target, place: &str) -> Vec<String> {
    let origin = Origin::new(&translator.root);
    let given = !origin.reference.is_empty();

    let fixed: [(&str, Value); 18] = [
        ("CI", "true".into()),
        ("GITHUB_ACTIONS", "true".into()),
        ("GITHUB_WORKFLOW", translator.workflow.as_str().into()),
        ("GITHUB_JOB", target.id.into()),
        ("GITHUB_REPOSITORY", origin.repository.as_str().into()),
        ("GITHUB_REPOSITORY_OWNER", origin.owner()),
        ("GITHUB_REF", if given { origin.reference(&translator.notes) } else { "".into() }),
        ("GITHUB_REF_NAME", if given { origin.short(&translator.notes) } else { "".into() }),
        ("GITHUB_REF_TYPE", origin.kind()),
        ("GITHUB_EVENT_NAME", "workflow_dispatch".into()),
        ("GITHUB_ACTOR", "synapse".into()),
        ("GITHUB_RUN_ATTEMPT", "1".into()),
        ("GITHUB_SERVER_URL", "https://github.com".into()),
        ("GITHUB_API_URL", "https://api.github.com".into()),
        ("GITHUB_GRAPHQL_URL", "https://api.github.com/graphql".into()),
        ("GITHUB_SHA", "".into()),
        ("RUNNER_NAME", "synapse".into()),
        ("RUNNER_ENVIRONMENT", "self-hosted".into()),
    ];

    let known = target.flow.inputs.iter().filter_map(|(name, value)| match value {
        Value::Json(value) => Some((name.as_str(), value.clone())),
        Value::Dynamic(_) => None,
    });

    let inputs: Object = known.collect();
    let event: Object = [("inputs", inputs.into()), ("repository", origin.event())].into_iter().collect();
    let fixed: Values = fixed.into_iter().map(|(name, value)| (name.to_string(), value)).collect();
    let mut lines = export_named(translator, &fixed, place);

    lines.push(
        "export GITHUB_RUN_ID=${SYNAPSE_RUN-0} GITHUB_RUN_NUMBER=${SYNAPSE_RUN-0} GITHUB_EVENT_PATH=$sy_root/f/event".into(),
    );
    lines.push(format!("printf '%s\\n' {} > \"$GITHUB_EVENT_PATH\"", quote(&Json::from(event).stringify(0))));

    lines
}
