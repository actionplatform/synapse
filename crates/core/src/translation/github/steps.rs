use std::rc::Rc;

use super::condition::{asks_status, source, STEP_STATUS};
use super::keys::STEP_KEYS;
use super::run::run_script;
use super::translator::{check_keys, check_place, Translator};
use super::types::{merged, Build, Doc, Outcome, Scope, Step};
use super::uses::run_uses;
use super::values::{evaluated, flag, known, results};
use super::variables::{export_named, variables};
use crate::translation::expression::{evaluate, template, Contexts, Item, Lookup};
use crate::translation::json::Json;
use crate::translation::shell::{is_identifier, quote, size_of, variable, Dynamic, Value};
use crate::translation::text::{prefix, trim};
use crate::translation::unsupported::{refuse, unsupported, Result};

const STEP_WORK: usize = 512;

pub fn run_steps(translator: &mut Translator, list: &[Doc], scope: &Scope, build: &mut Build) -> Result<()> {
    check_place(&scope.label)?;

    let work = STEP_WORK + scope.label.len() + size_of(&scope.env) + size_of(&scope.inputs) + size_of(&build.env);

    for (index, step) in list.iter().enumerate() {
        translator.budget.spend(work)?;

        let title = title(step, index);
        let place = format!("{}, step \"{}\"", scope.label, prefix(&title, 80));
        let id = step.get("id").filter(|id| id.truthy()).map(|id| format!("{}{}", scope.id, id.string())).unwrap_or_default();
        let start = build.body.len();

        if step.contains("timeout-minutes") {
            translator.notes.change("The time limit of a single step has no effect, the one of the job does");
        }

        check_keys(translator, step, STEP_KEYS, &[], &place);

        if let Err(failure) = run_step(translator, step, &id, &title, &place, scope, build) {
            let message = unsupported(failure)?;

            build.body.truncate(start);
            build.body.push(format!("sy_skip {} {}", quote(&format!("{title}: not supported")), quote(&id)));
            translator.notes.gap(format!("{place}: {message}"));
            remember(scope, step, skipped());
        }
    }

    Ok(())
}

fn title(step: &Doc, index: usize) -> String {
    let title = match step.some("name").or_else(|| step.some("uses")) {
        Some(name) => name.string(),
        None => {
            let run = step.get("run").map(Json::string).unwrap_or_default();

            trim(&run).split('\n').next().unwrap_or_default().to_string()
        }
    };

    if title.is_empty() {
        format!("step {}", index + 1)
    } else {
        title
    }
}

fn skipped() -> Outcome {
    Outcome {
        outcome: "skipped".into(),
        conclusion: "skipped".into(),
        outputs: Lookup::new(|_| Ok("".into())),
    }
}

fn remember(scope: &Scope, step: &Doc, outcome: Outcome) {
    let id = step.get("id").map(Json::string).unwrap_or_default();

    scope.steps.borrow_mut().insert(id, outcome);
}

fn run_step(
    translator: &mut Translator,
    raw: &Doc,
    id: &str,
    title: &str,
    place: &str,
    scope: &Scope,
    build: &mut Build,
) -> Result<()> {
    let functions = STEP_STATUS;
    let (mut contexts, inherited) = step_contexts(scope, build);
    let env = variables(raw.get("env"), &contexts, functions)?;
    let own = env.clone();

    contexts.insert(
        "env",
        Lookup::new(move |name| match own.get(name) {
            Some(value) if !value.is_null() => Ok(value.clone().into()),
            _ => inherited.get(name),
        })
        .into(),
    );

    let condition = raw.get("if").map(Json::string);

    let test = match &condition {
        None => true.into(),
        Some(text) => evaluate(source(text), &contexts, functions)?,
    };

    let name = match raw.get("name").filter(|name| name.truthy()) {
        Some(name) => template(&name.string(), &contexts, functions)?.word(),
        None => quote(title),
    };

    if !test.truthy() {
        build.body.push(format!("sy_skip {name} {}", quote(id)));
        remember(scope, raw, skipped());

        return Ok(());
    }

    let status = if condition.is_some_and(|text| asks_status(&text)) { "" } else { "sy_ok" };

    let test = match (status, &test) {
        ("", Value::Dynamic(test)) => test.test.clone(),
        ("", _) => "true".to_string(),
        (status, Value::Dynamic(test)) => format!("{status} && {}", test.test),
        (status, _) => status.to_string(),
    };

    let soft = flag(&known(evaluated(raw.get("continue-on-error"), &contexts, functions)?, "continue-on-error")?);
    let exported = export_named(translator, &merged(&scope.env, &env), place);
    let step = Step {
        raw,
        id,
        title,
        place,
        name,
        test,
        scope,
        contexts,
        functions,
        env,
        exported,
        soft,
        ran: ran(id),
    };

    if raw.contains("run") {
        return run_script(&step, build);
    }

    if !raw.get("uses").is_some_and(Json::truthy) {
        return refuse("it has neither \"run\" nor \"uses\"");
    }

    run_uses(translator, &step, build)
}

fn step_contexts(scope: &Scope, build: &Build) -> (Contexts, Lookup) {
    let (inner, outer, open) = (scope.env.clone(), build.env.clone(), Rc::clone(&build.open));

    let inherited = Lookup::new(move |name| {
        if let Some(value) = inner.get(name) {
            return Ok(value.clone().into());
        }

        if open.get() && is_identifier(name) {
            return Ok(variable(name).into());
        }

        Ok(outer.get(name).cloned().map_or_else(Item::null, Item::from))
    });

    let mut contexts = build.contexts.clone();
    let github = contexts.get("github").cloned();
    let (action, origin) = (scope.action.clone(), scope.source.clone());

    let github = Lookup::new(move |name| match (name.to_lowercase().as_str(), &github) {
        ("action_path", _) => Ok(action.clone().into()),
        ("action_ref", _) => Ok(origin.reference.as_str().into()),
        ("action_repository", _) => Ok(origin.repository.as_str().into()),
        (_, Some(Item::Lookup(github))) => github.get(name),
        _ => Ok(Item::null()),
    });

    contexts.insert("inputs", Lookup::values(scope.inputs.clone()).into());
    contexts.insert("steps", results(&scope.steps).into());
    contexts.insert("github", github.into());
    contexts.insert("env", inherited.clone().into());

    (contexts, inherited)
}

fn ran(id: &str) -> Outcome {
    let id = quote(id);
    let mark = |field: &str| Dynamic::new(format!("\"$(sy_get {id} .{field})\"")).into();

    Outcome {
        outcome: mark("outcome"),
        conclusion: mark("conclusion"),
        outputs: Lookup::new(move |output| Ok(Dynamic::new(format!("\"$(sy_get {id} {})\"", quote(output))).into())),
    }
}
