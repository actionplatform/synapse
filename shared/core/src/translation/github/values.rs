use std::rc::Rc;

use super::types::{Doc, Steps};
use crate::translation::budget::Budget;
use crate::translation::expression::{template, Contexts, Functions, Item, Lookup};
use crate::translation::json::Json;
use crate::translation::shell::{quote_all, words, Value};
use crate::translation::text::is_word;
use crate::translation::unsupported::{refuse, Result};

const WORDS_SHARE: usize = 16;

pub fn many(value: Option<&Json>) -> Vec<String> {
    match value {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Array(items)) => items.iter().map(Json::coerced).collect(),
        Some(value) => vec![value.coerced()],
    }
}

pub fn arguments(text: &str, budget: &Budget) -> Result<Vec<String>> {
    budget.spend(text.len() + text.len().saturating_mul(text.len()) / WORDS_SHARE)?;

    Ok(quote_all(&words(text)))
}

pub fn key(text: &str) -> String {
    let name: String = text
        .chars()
        .flat_map(|letter| std::iter::repeat_n(if is_word(letter) { letter } else { '_' }, letter.len_utf16()))
        .collect();

    name.to_uppercase()
}

pub fn record(value: Option<&Json>) -> Doc {
    match value {
        Some(Json::Object(object)) => Rc::clone(object),
        _ => Doc::default(),
    }
}

pub fn text(value: Option<&Json>) -> Option<Json> {
    value.filter(|value| matches!(value, Json::String(_))).cloned()
}

pub fn flag(value: &Json) -> bool {
    value.string().to_lowercase() == "true"
}

pub fn results(steps: &Steps) -> Lookup {
    let steps = Rc::clone(steps);

    Lookup::new(move |name| {
        let Some(found) = steps.borrow().get(name).cloned() else {
            return Ok(Item::null());
        };

        let lookup = Lookup::new(move |field| {
            Ok(match field {
                "outputs" => found.outputs.clone().into(),
                "outcome" => found.outcome.clone().into(),
                "conclusion" => found.conclusion.clone().into(),
                _ => Item::null(),
            })
        });

        Ok(lookup.into())
    })
}

pub fn known(value: Value, purpose: &str) -> Result<Json> {
    match value {
        Value::Json(value) => Ok(value),
        Value::Dynamic(_) => refuse(format!("{purpose} depends on a value that is known only while the job runs")),
    }
}

pub fn leaves<'a>(values: impl Iterator<Item = &'a Json>) -> Vec<String> {
    let mut found = Vec::new();

    for value in values {
        match value {
            Json::Array(items) => found.extend(leaves(items.iter())),
            Json::Object(object) => found.extend(leaves(object.values())),
            value => found.extend(Some(value.string()).filter(|text| !text.is_empty())),
        }
    }

    found
}

pub fn evaluated(value: Option<&Json>, contexts: &Contexts, functions: Functions) -> Result<Value> {
    match value {
        None | Some(Json::Null) => Ok("".into()),
        Some(Json::String(text)) => template(text, contexts, functions),
        Some(value) => Ok(value.clone().into()),
    }
}
