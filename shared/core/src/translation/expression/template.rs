use std::ops::Range;

use super::{evaluate, Contexts, Functions};
use crate::translation::shell::{concat, Value};
use crate::translation::unsupported::Result;

const TEMPLATE_WORK: usize = 64;

pattern!(WHOLE, "^", space!(), r"*\$\{\{((?:'(?:[^']|'')*'|[^'])*?)\}\}", space!(), "*$");

pub fn template(text: &str, contexts: &Contexts, functions: Functions) -> Result<Value> {
    let mut parts: Vec<Value> = Vec::new();
    let mut end = 0;

    contexts.budget.spend(text.len() + TEMPLATE_WORK)?;

    for place in expressions(text) {
        if place.start > end {
            parts.push(text[end..place.start].into());
        }

        parts.push(evaluate(&text[place.start + 3..place.end - 2], contexts, functions)?);
        end = place.end;
    }

    if parts.len() == 1 && end == text.len() {
        return Ok(parts.remove(0));
    }

    parts.push(text[end..].into());

    let value = concat(parts);

    contexts.budget.spend(value.size())?;

    Ok(value)
}

fn expressions(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut last = [0; 2];
    let mut quotes = 0;

    for (index, byte) in bytes.iter().enumerate() {
        quotes ^= usize::from(*byte == b'\'');

        if bytes[index..].starts_with(b"}}") {
            last[quotes] = index;
        }
    }

    let mut found = Vec::new();
    let mut open: Option<(usize, usize)> = None;

    quotes = 0;

    for (index, byte) in bytes.iter().enumerate() {
        quotes ^= usize::from(*byte == b'\'');

        match open {
            Some((start, parity)) if index >= start + 3 && quotes == parity && bytes[index..].starts_with(b"}}") => {
                found.push(start..index + 2);
                open = None;
            }
            None if bytes[index..].starts_with(b"${{") && last[quotes] >= index + 3 => open = Some((index, quotes)),
            _ => {}
        }
    }

    found
}

pub fn unwrap(text: &str) -> &str {
    WHOLE.captures(text).and_then(|found| found.get(1)).map_or(text, |inner| inner.as_str())
}
