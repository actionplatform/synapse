use crate::translation::expression::{condition, evaluate, unwrap, Contexts, Functions};
use crate::translation::json::Json;
use crate::translation::plan::When;
use crate::translation::shell::{Dynamic, Value};
use crate::translation::unsupported::Result;

pattern!(STATUS, r"(?-u:\b)(?i-u:always|success|failure|cancelled)", space!(), r"*\(");

pub const NONE: Functions = &[];

pub const STEP_STATUS: Functions = &[
    ("success", || Dynamic::tested(r#""$(sy_ok && echo true || echo false)""#, "sy_ok").into()),
    ("failure", || Dynamic::tested(r#""$(sy_ok && echo false || echo true)""#, "{ ! sy_ok; }").into()),
    ("always", || true.into()),
    ("cancelled", || false.into()),
];

const AFTER_SUCCESS: Functions =
    &[("success", || true.into()), ("failure", || false.into()), ("always", || true.into()), ("cancelled", || false.into())];

const AFTER_FAILURE: Functions =
    &[("success", || false.into()), ("failure", || true.into()), ("always", || true.into()), ("cancelled", || false.into())];

pub struct Gate {
    pub when: When,
    pub test: String,
}

pub fn asks_status(text: &str) -> bool {
    STATUS.is_match(text)
}

pub fn source(text: &str) -> &str {
    match unwrap(text) {
        "" => "true",
        inner => inner,
    }
}

pub fn gate(text: Option<&Json>, contexts: &Contexts, needs: &[String]) -> Result<Gate> {
    let Some(text) = text else {
        return Ok(Gate {
            when: When::Success,
            test: String::new(),
        });
    };

    let text = text.string();
    let source = source(&text);
    let good = evaluate(source, contexts, AFTER_SUCCESS)?;

    let bad = if !needs.is_empty() && asks_status(source) { evaluate(source, contexts, AFTER_FAILURE)? } else { false.into() };

    let when = match (good.truthy(), bad.truthy()) {
        (true, true) => When::Always,
        (true, false) => When::Success,
        (false, true) => When::Failure,
        (false, false) => When::Never,
    };

    let test = if matches!((&good, &bad), (Value::Json(_), Value::Json(_))) {
        String::new()
    } else {
        format!("if [ \"${{SYNAPSE_NEEDS-success}}\" = success ]; then {}; else {}; fi", condition(&good), condition(&bad))
    };

    Ok(Gate { when, test })
}
