use std::rc::Rc;

use super::steps::run_steps;
use super::translator::Translator;
use super::types::{Build, Defaults, Doc, Outcome, Scope, Step, Steps};
use super::uses::Action;
use super::values::{record, results};
use crate::translation::expression::{template, Contexts, Lookup};
use crate::translation::json::Json;
use crate::translation::shell::{quote, Dynamic, Values};
use crate::translation::unsupported::Result;

pub fn run_composite(translator: &mut Translator, step: &Step, build: &mut Build, action: &Action, label: &str) -> Result<()> {
    let Action {
        local,
        source,
        values,
        runs,
        metadata,
        base,
        fetch,
        inner,
        ..
    } = action;

    let name = match step.raw.some("id") {
        Some(id) => id.string(),
        None => {
            build.count += 1;

            format!("n{}", build.count)
        }
    };

    let nested = Scope {
        id: format!("{}{name}.", step.scope.id),
        label: format!("{}, {label}", step.scope.label),
        inputs: values.clone(),
        steps: Steps::default(),
        env: step.environment(),
        action: Dynamic::new(base).into(),
        source: if *local { step.scope.source.clone() } else { source.clone() },
        defaults: Defaults::default(),
        depth: step.scope.depth + 1,
    };

    let list: Vec<Doc> = match runs.get("steps") {
        Some(Json::Array(steps)) => steps.iter().map(|step| record(Some(step))).collect(),
        _ => Vec::new(),
    };

    let start = build.body.len();

    run_steps(translator, &list, &nested, build)?;

    let body = build.body.split_off(start);
    let mut lines = vec!["sy_enter".to_string()];

    if !local && Json::Object(Rc::clone(runs)).stringify(0).to_ascii_lowercase().contains("action_path") {
        lines.push(format!("{fetch} || sy_code=1"));
    }

    lines.push(format!("export GITHUB_ACTION_PATH={base}"));
    lines.extend(body);
    lines.push(format!("sy_leave {} {}", quote(step.id), u8::from(step.soft)));
    step.wrap(build, lines);

    let mut contexts = inner.clone();

    contexts.insert("steps", results(&nested.steps).into());
    step.remember(Outcome {
        outputs: outputs(step, metadata, contexts),
        ..step.ran.clone()
    });

    Ok(())
}

fn outputs(step: &Step, metadata: &Doc, contexts: Contexts) -> Lookup {
    let functions = step.functions;

    let outputs: Values = record(metadata.get("outputs"))
        .iter()
        .map(|(name, spec)| (name.to_lowercase(), record(Some(spec)).get("value").map(Json::string).unwrap_or_default().into()))
        .collect();

    Lookup::new(move |name| match outputs.get(&name.to_lowercase()) {
        Some(crate::translation::shell::Value::Json(Json::String(text))) => Ok(template(text, &contexts, functions)?.into()),
        _ => Ok("".into()),
    })
}
