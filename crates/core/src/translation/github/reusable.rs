use std::collections::HashMap;

use super::condition::{gate, Gate, NONE};
use super::files::read_file;
use super::jobs::{results_of, run_jobs};
use super::translator::{Translator, MAX_DEPTH};
use super::types::{Flow, Group, Source, Target};
use super::values::{evaluated, record};
use super::variables::variables;
use crate::translation::expression::{template, Lookup};
use crate::translation::json::Json;
use crate::translation::plan::When;
use crate::translation::shell::Values;
use crate::translation::unsupported::{refuse, Result};
use crate::translation::yaml;

pattern!(REMOTE, r"^([0-9A-Za-z_.-]+/[0-9A-Za-z_.-]+)/([^\n\r\x{2028}\x{2029}]+)@([^\n\r\x{2028}\x{2029}]+)$");

pub fn reusable(translator: &mut Translator, target: &Target, group: &mut Group) -> Result<()> {
    let Target {
        job,
        id,
        suffix,
        label,
        contexts,
        flow,
        needs,
    } = target;
    let uses = job.get("uses").map(Json::string).unwrap_or_default();
    let local = uses.strip_prefix("./");

    let (source, path) = match (local, REMOTE.captures(&uses)) {
        (Some(path), _) => (flow.source.clone(), path.to_string()),
        (None, Some(found)) => (
            Source {
                repository: found[1].to_string(),
                reference: found[3].to_string(),
            },
            found[2].to_string(),
        ),
        (None, None) => return refuse(format!("cannot read the reusable workflow \"{uses}\"")),
    };

    if flow.depth >= MAX_DEPTH {
        return refuse("the reusable workflows are nested too deep");
    }

    let Gate { when, test } = gate(job.get("if"), contexts, needs)?;

    if !test.is_empty() {
        return refuse("its condition depends on a value that is known only while the jobs run");
    }

    if when == When::Never || flow.when == When::Never {
        let stage = translator.names.next(&target.stage());

        translator.idle(&stage, label, "Its condition is false", needs, target.groups(group));
        group.stages.push(stage);

        return Ok(());
    }

    translator.checkout |= local.is_some();

    let Some(text) = read_file(translator, &source, &path)? else {
        return refuse(format!("cannot read {uses}: the file does not exist or the repository is private"));
    };

    let doc = record(Some(&yaml::parse(&text)?));
    let spec = record(record(doc.get("on")).get("workflow_call"));
    let given = variables(job.get("with"), contexts, NONE)?;
    let mut inputs = Values::new();

    for (name, value) in record(spec.get("inputs")).iter() {
        let value = record(Some(value));

        let input = match (given.get(name).filter(|value| !value.is_null()), value.some("default")) {
            (Some(given), _) => given.clone(),
            (None, None) if matches!(value.get("type"), Some(Json::String(kind)) if kind == "boolean") => false.into(),
            (None, default) => evaluated(default, contexts, NONE)?,
        };

        inputs.insert(name.clone(), input);
    }

    if local.is_none() {
        translator.sources.insert(uses.clone());
    }

    let dash = if suffix.is_empty() { "" } else { "-" };

    let called = Flow {
        source,
        inputs: inputs.clone(),
        prefix: format!("{}{id}-{suffix}{dash}", flow.prefix),
        label: format!("{label} / "),
        needs: needs.to_vec(),
        when,
        groups: target.groups(group),
        depth: flow.depth + 1,
    };

    let inner = run_jobs(translator, &doc, &called)?;

    group.stages.extend(inner.values().flat_map(|item| item.stages.clone()));

    let outputs: HashMap<String, String> = record(spec.get("outputs"))
        .iter()
        .map(|(name, value)| (name.to_lowercase(), record(Some(value)).get("value").map(Json::string).unwrap_or_default()))
        .collect();

    let mut contexts = contexts.clone();

    contexts.insert("inputs", Lookup::values(inputs).into());
    contexts.insert("jobs", results_of(inner).into());

    group.outputs = Lookup::new(move |name| {
        let text = outputs.get(&name.to_lowercase()).map(String::as_str).unwrap_or_default();

        Ok(template(text, &contexts, NONE)?.into())
    });

    Ok(())
}
