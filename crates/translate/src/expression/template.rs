use super::{evaluate, Contexts, Functions};
use crate::shell::{concat, Value};
use crate::unsupported::Result;

pattern!(TEMPLATE, r"\$\{\{((?:'(?:[^']|'')*'|[^'])*?)\}\}");
pattern!(WHOLE, "^", space!(), r"*\$\{\{((?:'(?:[^']|'')*'|[^'])*?)\}\}", space!(), "*$");

pub fn template(text: &str, contexts: &Contexts, functions: Functions) -> Result<Value> {
    let mut parts: Vec<Value> = Vec::new();
    let mut end = 0;

    for found in TEMPLATE.captures_iter(text) {
        let place = found.get(0).expect("the whole match");

        if place.start() > end {
            parts.push(text[end..place.start()].into());
        }

        parts.push(evaluate(&found[1], contexts, functions)?);
        end = place.end();
    }

    if parts.len() == 1 && end == text.len() {
        return Ok(parts.remove(0));
    }

    parts.push(text[end..].into());

    Ok(concat(parts))
}

pub fn unwrap(text: &str) -> &str {
    WHOLE.captures(text).and_then(|found| found.get(1)).map_or(text, |inner| inner.as_str())
}
