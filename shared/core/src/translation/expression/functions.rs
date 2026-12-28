use super::compare::same;
use super::evaluate::known;
use super::{flag, Functions};
use crate::translation::budget::Budget;
use crate::translation::json::Json;
use crate::translation::shell::{concat, quote, Dynamic, Value};
use crate::translation::text::prefix;
use crate::translation::unsupported::{refuse, Result};

pattern!(PIECE, r"\{\{|\}\}|\{[0-9]+\}");

pub fn call(name: &str, args: Vec<Value>, functions: Functions, budget: &Budget) -> Result<Value> {
    if let Some((_, function)) = functions.iter().find(|(item, _)| *item == name) {
        return Ok(function());
    }

    match name {
        "contains" | "startswith" | "endswith" => search(name, &args, budget),
        "format" => format(&args, budget),
        "join" => join(&args, budget),
        "tojson" => match args.first() {
            Some(value) => Ok(written(&constant(Some(value), "toJSON")?, budget)?.into()),
            None => Ok("undefined".into()),
        },
        "fromjson" => {
            let text = constant(args.first(), "fromJSON")?.string();

            match Json::parse(&text) {
                Some(value) => Ok(value.into()),
                None => refuse(format!("fromJSON cannot read \"{}\"", prefix(&text, 60))),
            }
        }
        "hashfiles" => {
            let mut patterns = Vec::new();

            for arg in &args {
                let pattern = constant(Some(arg), "hashFiles")?.string().replace("**/", "*").replace("**", "*");

                patterns.push(quote(&pattern));
            }

            Ok(Dynamic::new(format!("\"$(sy_hash {})\"", patterns.join(" "))).into())
        }
        _ => refuse(format!("the function {name}() is not supported")),
    }
}

fn constant(value: Option<&Value>, purpose: &str) -> Result<Json> {
    value.map_or_else(|| Ok("undefined".into()), |value| known(value.clone().into(), purpose))
}

fn written(value: &Json, budget: &Budget) -> Result<String> {
    let left = budget.left();
    let text = value.stringify_within(2, left);

    budget.spend(text.as_ref().map_or(left.saturating_add(1), String::len))?;

    Ok(text.unwrap_or_default())
}

fn search(name: &str, args: &[Value], budget: &Budget) -> Result<Value> {
    let missing = Value::from("undefined");
    let text = args.first().unwrap_or(&missing);
    let part = args.get(1).unwrap_or(&missing);

    let (text, value) = match (text, part) {
        (Value::Json(Json::Array(items)), Value::Dynamic(part)) => {
            budget.spend(items.iter().map(|item| item.size() + part.word.len()).sum())?;

            let tests: Vec<String> =
                items.iter().map(|item| format!("sy_same {} {}", quote(&item.string()), part.word)).collect();
            let tests = if tests.is_empty() { "false".to_string() } else { tests.join(" || ") };

            return Ok(flag(format!("{{ {tests}; }}")));
        }
        (Value::Json(Json::Object(_)), Value::Dynamic(_)) => return Ok(flag("{ false; }")),
        (Value::Json(text), Value::Json(value)) => (text, value),
        _ => return Ok(flag(format!("sy_match {name} {} {}", text.word(), part.word()))),
    };

    if let Json::Array(items) = text {
        budget.spend(items.iter().map(|item| item.size() + value.size()).sum())?;

        return Ok((name == "contains" && args.len() > 1 && items.iter().any(|item| same(item, value))).into());
    }

    let (text, part) = (text.string().to_lowercase(), value.string().to_lowercase());

    let found = match name {
        "contains" => text.contains(&part),
        "startswith" => text.starts_with(&part),
        _ => text.ends_with(&part),
    };

    Ok(found.into())
}

fn format(args: &[Value], budget: &Budget) -> Result<Value> {
    let text = constant(args.first(), "format")?.string();
    let mut parts: Vec<Value> = Vec::new();
    let mut end = 0;

    for piece in PIECE.find_iter(&text) {
        parts.push(text[end..piece.start()].into());
        end = piece.end();

        parts.push(match piece.as_str() {
            "{{" => "{".into(),
            "}}" => "}".into(),
            place => {
                let index = place[1..place.len() - 1].parse::<usize>().ok().and_then(|index| index.checked_add(1));

                let value = index.and_then(|index| args.get(index));

                budget.spend(value.map_or(0, Value::size))?;

                value.cloned().unwrap_or_else(|| "".into())
            }
        });
    }

    parts.push(text[end..].into());

    Ok(concat(parts))
}

fn join(args: &[Value], budget: &Budget) -> Result<Value> {
    let items = match constant(args.first(), "join")? {
        Json::Array(items) => items,
        other => return Ok(other.string().into()),
    };

    let separator = match args.get(1) {
        Some(_) => constant(args.get(1), "join")?.string(),
        None => ",".to_string(),
    };

    budget.spend(items.iter().map(|item| item.size() + separator.len()).sum())?;

    let items: Vec<String> = items.iter().map(Json::string).collect();

    Ok(items.join(&separator).into())
}
