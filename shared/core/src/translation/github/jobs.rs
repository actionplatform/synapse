use std::collections::HashMap;
use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};

use super::condition::NONE;
use super::contexts::shared_contexts;
use super::job::build_job;
use super::keys::{IGNORED_JOB_KEYS, JOB_KEYS};
use super::reusable::reusable;
use super::translator::{check_keys, check_place, Translator};
use super::types::{Doc, Flow, Group, Target};
use super::values::{evaluated, key, known, leaves, many, record};
use crate::translation::expression::{Contexts, Item, Lookup};
use crate::translation::json::{Json, Object};
use crate::translation::matrix::matrices;
use crate::translation::shell::{size_of, variable};
use crate::translation::unsupported::{unsupported, Failure, Result};

const MAX_JOBS: usize = 256;
const JOB_WORK: usize = 1 << 14;
const NEED_WORK: usize = 64;

pub type Groups = IndexMap<String, Group>;

pub fn run_jobs(translator: &mut Translator, doc: &Doc, flow: &Flow) -> Result<Groups> {
    let jobs = record(doc.get("jobs"));
    let mut groups = Groups::new();
    let mut waiting: IndexSet<&String> = jobs.keys().collect();

    if waiting.is_empty() {
        return Err(Failure::broken("the workflow has no jobs"));
    }

    let mut needs: HashMap<&str, Vec<String>> = HashMap::new();

    for (id, job) in jobs.iter() {
        let job = record(Some(job));
        let direct = job.get("needs");

        translator.budget.spend(direct.map_or(0, Json::weight))?;
        needs.insert(id, many(direct));
    }

    for (id, direct) in &needs {
        if let Some(unknown) = direct.iter().find(|need| !jobs.contains(need)) {
            return Err(Failure::broken(format!("Stage \"{id}\" depends on unknown stage \"{unknown}\".")));
        }
    }

    while !waiting.is_empty() {
        translator.budget.spend(waiting.iter().map(|id| needs[id.as_str()].len() + 1).sum())?;

        let is_ready = |id: &str| needs[id].iter().all(|need| groups.contains_key(need));
        let ready: Vec<&String> = waiting.iter().copied().filter(|id| is_ready(id)).collect();

        if ready.is_empty() {
            return Err(Failure::broken("the workflow has a dependency cycle"));
        }

        for id in ready {
            let group = run_job(translator, id, &record(jobs.get(id)), doc, flow, &groups)?;

            groups.insert(id.clone(), group);
            waiting.shift_remove(id);
        }
    }

    Ok(groups)
}

pub fn results_of(groups: IndexMap<String, Group>) -> Lookup {
    Lookup::new(move |name| {
        let Some(found) = groups.get(name).cloned() else {
            return Ok(Item::null());
        };

        let lookup = Lookup::new(move |field| {
            Ok(match field {
                "result" => variable(&format!("SYNAPSE_RESULT_{}", found.key)).into(),
                "outputs" => found.outputs.clone().into(),
                _ => Item::null(),
            })
        });

        Ok(lookup.into())
    })
}

fn run_job(translator: &mut Translator, id: &str, job: &Doc, doc: &Doc, flow: &Flow, done: &Groups) -> Result<Group> {
    let place = format!("Job \"{}{id}\"", flow.label);

    check_place(&place)?;
    translator.budget.spend(JOB_WORK + size_of(&flow.inputs))?;

    let mut group = Group {
        key: key(&format!("{}{id}", flow.prefix)),
        stages: Vec::new(),
        outputs: Lookup::new(|_| Ok("".into())),
    };
    let direct = many(job.get("needs"));
    let strategy = record(job.get("strategy"));

    let needs: Vec<String> =
        if direct.is_empty() { flow.needs.clone() } else { direct.iter().flat_map(|need| done[need].stages.clone()).collect() };

    translator.budget.spend(needs.iter().map(|need| need.len() + NEED_WORK).sum())?;
    check_keys(translator, job, JOB_KEYS, IGNORED_JOB_KEYS, &place);

    let mut contexts = shared_contexts(translator, &flow.inputs, id);

    contexts.insert("needs", results_of(direct.iter().map(|need| (need.clone(), done[need].clone())).collect()).into());

    let rows = match matrix_rows(&strategy, &contexts) {
        Ok(rows) => rows,
        Err(failure) => {
            leave_out(translator, id, &format!("{}{id}", flow.label), failure, &needs, flow, &mut group)?;

            Vec::new()
        }
    };

    if translator.stages.len() + rows.len() > MAX_JOBS {
        return Err(Failure::broken(format!("the workflow makes more than {MAX_JOBS} jobs")));
    }

    let fail_fast = !matches!(strategy.get("fail-fast"), Some(Json::Bool(false)));

    if rows.len() > 1 && fail_fast {
        translator.notes.change("When one job of a matrix fails, the others keep running");
    }

    if strategy.contains("max-parallel") {
        translator.notes.change(format!("{place}: \"max-parallel\" has no effect"));
    }

    let total = rows.len();

    for (index, matrix) in rows.into_iter().enumerate() {
        translator.budget.spend(JOB_WORK + matrix.weight())?;

        let parts = if strategy.contains("matrix") { leaves(matrix.values()) } else { Vec::new() };
        let values = if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) };
        let label = format!("{}{id}{values}", flow.label);
        let mut local = contexts.clone();

        let position: Object = [
            ("job-index", Json::Number(index as f64)),
            ("job-total", Json::Number(total as f64)),
            ("fail-fast", Json::Bool(fail_fast)),
        ]
        .into_iter()
        .collect();

        local.insert("matrix", Json::Object(matrix).into());
        local.insert("strategy", Json::from(position).into());

        let target = Target {
            job,
            id,
            suffix: parts.join("-"),
            label: label.clone(),
            contexts: local,
            flow,
            needs: &needs,
        };

        let built = if job.get("uses").is_some_and(Json::truthy) {
            reusable(translator, &target, &mut group)
        } else {
            build_job(translator, &target, doc, &mut group)
        };

        if let Err(failure) = built {
            leave_out(translator, id, &label, failure, &needs, flow, &mut group)?;
        }
    }

    Ok(group)
}

fn leave_out(
    translator: &mut Translator,
    id: &str,
    label: &str,
    failure: Failure,
    needs: &[String],
    flow: &Flow,
    group: &mut Group,
) -> Result<()> {
    let message = unsupported(failure)?;
    let stage = translator.names.next(&format!("{}{id}", flow.prefix));
    let mut groups = flow.groups.clone();

    groups.push(group.key.clone());
    translator.notes.gap(format!("Job \"{label}\": {message}"));
    translator.idle(&stage, label, "Not supported", needs, groups);
    group.stages.push(stage);

    Ok(())
}

fn matrix_rows(strategy: &Doc, contexts: &Contexts) -> Result<Vec<Rc<Object>>> {
    match strategy.get("matrix") {
        None => Ok(vec![Rc::default()]),
        Some(matrix) => {
            contexts.budget.spend(matrix.weight())?;

            matrices(&resolve(matrix, contexts)?, &contexts.budget)
        }
    }
}

fn resolve(value: &Json, contexts: &Contexts) -> Result<Json> {
    match value {
        Json::Null => Ok(Json::Null),
        Json::Array(items) => Ok(items.iter().map(|item| resolve(item, contexts)).collect::<Result<Vec<_>>>()?.into()),
        Json::Object(object) => {
            let items = object.iter().map(|(name, item)| Ok((name.clone(), resolve(item, contexts)?)));

            Ok(items.collect::<Result<Object>>()?.into())
        }
        value => known(evaluated(Some(value), contexts, NONE)?, "the matrix"),
    }
}
