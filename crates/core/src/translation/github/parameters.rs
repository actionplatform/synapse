use super::types::Doc;
use super::values::{many, record};
use crate::translation::json::Json;
use crate::translation::plan::{Kind, Parameter};

pub fn parameters(doc: &Doc) -> Vec<Parameter> {
    let triggers = record(doc.get("on"));
    let trigger = record(triggers.some("workflow_dispatch").or_else(|| triggers.get("workflow_call")));
    let inputs = record(trigger.get("inputs"));

    inputs.iter().map(|(name, raw)| parameter(name, &record(Some(raw)))).collect()
}

fn parameter(name: &str, spec: &Doc) -> Parameter {
    let kind = match spec.get("type") {
        Some(Json::String(kind)) if kind == "boolean" => Kind::Boolean,
        Some(Json::String(kind)) if kind == "choice" => Kind::Choice,
        _ => Kind::String,
    };

    let options = many(spec.get("options"));

    let value = match (spec.some("default"), kind) {
        (Some(value), _) => value.string(),
        (None, Kind::Boolean) => "false".to_string(),
        (None, Kind::Choice) => options.first().cloned().unwrap_or_default(),
        (None, Kind::String) => String::new(),
    };

    Parameter {
        name: name.to_string(),
        description: spec.get("description").map(Json::string).unwrap_or_default(),
        kind,
        options,
        value,
        required: matches!(spec.get("required"), Some(Json::Bool(true))),
    }
}
