use super::translator::Translator;
use super::values::{evaluated, known, record};
use crate::translation::expression::{template, Contexts, Functions};
use crate::translation::json::Json;
use crate::translation::script::exportable;
use crate::translation::shell::{is_identifier, Values};
use crate::translation::unsupported::Result;

const NAME_WORK: usize = 32;

pub fn variables(values: Option<&Json>, contexts: &Contexts, functions: Functions) -> Result<Values> {
    let raw = match values {
        Some(Json::String(text)) => record(Some(&known(template(text, contexts, functions)?, "the list of variables")?)),
        values => record(values),
    };

    contexts.budget.spend(raw.keys().map(|name| name.len() + NAME_WORK).sum())?;

    raw.iter().map(|(name, value)| Ok((name.clone(), evaluated(Some(value), contexts, functions)?))).collect()
}

pub fn export_named(translator: &Translator, values: &Values, place: &str) -> Vec<String> {
    for name in values.keys().filter(|name| !is_identifier(name)) {
        translator.notes.change(format!("{place}: the variable \"{name}\" is left out, a shell cannot hold this name"));
    }

    exportable(values)
}
