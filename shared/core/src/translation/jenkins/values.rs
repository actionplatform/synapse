use std::rc::Rc;

use super::translator::Translator;
use super::types::Context;
use crate::translation::expression::{condition, flag};
use crate::translation::groovy::{Argument, Expression, Part};
use crate::translation::json::Json;
use crate::translation::shell::{concat, quote, variable, Dynamic, Value};
use crate::translation::text::trim;
use crate::translation::unsupported::{refuse, Failure, Result};

const MAX_LISTS: usize = 500;

const RUNTIME: [&str; 13] = [
    "WORKSPACE",
    "BUILD_NUMBER",
    "BUILD_ID",
    "BUILD_TAG",
    "BRANCH_NAME",
    "GIT_BRANCH",
    "GIT_COMMIT",
    "GIT_URL",
    "JOB_NAME",
    "NODE_NAME",
    "STAGE_NAME",
    "PATH",
    "HOME",
];

pub fn negate(value: Value) -> Value {
    match value {
        Value::Dynamic(value) => flag(format!("{{ ! {}; }}", value.test)),
        Value::Json(value) => (!value.truthy()).into(),
    }
}

pub fn resolve(translator: &mut Translator, expression: &Expression, context: &Context) -> Result<Value> {
    let value = evaluate(translator, expression, context)?;

    translator.budget.spend(value.size())?;

    Ok(value)
}

fn evaluate(translator: &mut Translator, expression: &Expression, context: &Context) -> Result<Value> {
    match expression {
        Expression::Text(parts) => resolve_parts(translator, None, parts, context),
        Expression::Constant(value) => Ok(value.clone().into()),
        Expression::Name(name) => lookup_name(translator, name, context, true),
        Expression::Member(target, name) => match target.as_ref() {
            Expression::Name(target) if target == "env" => lookup_name(translator, name, context, false),
            Expression::Name(target) if target == "params" => Ok(translator.params.get(name).cloned().unwrap_or_default().into()),
            _ => refuse(format!("\"{name}\" is scripted code, which is not supported")),
        },
        Expression::Not(target) => Ok(negate(resolve(translator, target, context)?)),
        Expression::Choice { test, yes, no } => {
            let test = match resolve(translator, test, context)? {
                Value::Json(test) => return resolve(translator, if test.truthy() { yes } else { no }, context),
                Value::Dynamic(test) => test.test,
            };

            let yes = resolve(translator, yes, context)?.word();
            let no = resolve(translator, no, context)?.word();

            Ok(Dynamic::new(format!("\"$(if {test}; then printf %s {yes}; else printf %s {no}; fi)\"")).into())
        }
        Expression::Binary(..) => chain(translator, expression, context),
        Expression::Call(target, args) => method(translator, target, args, context),
        Expression::List(items) => list(translator, items, context),
    }
}

pub fn resolve_parts(translator: &mut Translator, start: Option<&str>, parts: &[Part], context: &Context) -> Result<Value> {
    let mut values: Vec<Value> = start.map(Value::from).into_iter().collect();

    for part in parts {
        values.push(match part {
            Part::Text(text) => text.as_str().into(),
            Part::Value(value) => resolve(translator, value, context)?,
        });
    }

    Ok(concat(values))
}

fn list(translator: &mut Translator, items: &[Argument], context: &Context) -> Result<Value> {
    let mut values = Vec::new();

    for item in items {
        let Value::Json(value) = resolve(translator, &item.value, context)? else {
            return refuse("a list holds a value that is known only while the job runs");
        };

        values.push(value);
    }

    if values.iter().any(|value| matches!(value, Json::Array(_))) {
        translator.lists += 1;
    }

    if translator.lists > MAX_LISTS {
        return Err(Failure::broken("the lists are nested too deep"));
    }

    Ok(values.into())
}

pub fn lookup_name(translator: &Translator, name: &str, context: &Context, bare: bool) -> Result<Value> {
    let given = |value: &&Value| !value.is_null();

    if let Some(value) = translator.globals.get(name).filter(|_| bare).filter(given) {
        return Ok(value.clone());
    }

    if let Some(value) = context.local.borrow().get(name).filter(given).or_else(|| context.env.get(name).filter(given)) {
        return Ok(value.clone());
    }

    if !bare {
        return Ok(variable(name));
    }

    match translator.params.get(name) {
        Some(value) => Ok(value.clone().into()),
        None if RUNTIME.contains(&name) => Ok(variable(name)),
        None => refuse(format!("\"{name}\" has no value here")),
    }
}

fn identical(left: &Json, right: &Json) -> bool {
    match (left, right) {
        (Json::Null, Json::Null) => true,
        (Json::Bool(left), Json::Bool(right)) => left == right,
        (Json::Number(left), Json::Number(right)) => left == right,
        (Json::String(left), Json::String(right)) => left == right,
        (Json::Array(left), Json::Array(right)) => Rc::ptr_eq(left, right),
        _ => false,
    }
}

fn chain(translator: &mut Translator, expression: &Expression, context: &Context) -> Result<Value> {
    let mut first = expression;
    let mut links = Vec::new();

    while let Expression::Binary(operator, left, right) = first {
        links.push((operator, right));
        first = left;
    }

    let mut value = resolve(translator, first, context)?;

    for (operator, right) in links.into_iter().rev() {
        value = binary(translator, operator, value, right, context)?;
        translator.budget.spend(value.size())?;
    }

    Ok(value)
}

fn binary(translator: &mut Translator, operator: &str, left: Value, second: &Expression, context: &Context) -> Result<Value> {
    if operator == "&&" || operator == "||" {
        let and = operator == "&&";

        if matches!(&left, Value::Json(left) if left.truthy() != and) {
            return Ok((!and).into());
        }

        let right = resolve(translator, second, context)?;

        return Ok(match (left, right) {
            (Value::Dynamic(left), right) => flag(format!("{{ {} {operator} {}; }}", left.test, condition(&right))),
            (Value::Json(_), Value::Dynamic(right)) => flag(right.test),
            (Value::Json(_), Value::Json(right)) => right.truthy().into(),
        });
    }

    let right = resolve(translator, second, context)?;

    if operator == "+" {
        return Ok(match (&left, &right) {
            (Value::Json(Json::Number(left)), Value::Json(Json::Number(right))) => Json::Number(left + right).into(),
            _ => concat(vec![left, right]),
        });
    }

    if operator != "==" && operator != "!=" {
        return refuse(format!("the operator \"{operator}\" is not supported"));
    }

    let equal = match (&left, &right) {
        (Value::Json(left), Value::Json(right)) => identical(left, right).into(),
        _ => flag(format!("[ {} = {} ]", left.word(), right.word())),
    };

    Ok(if operator == "==" { equal } else { negate(equal) })
}

fn method(translator: &mut Translator, target: &Expression, args: &[Argument], context: &Context) -> Result<Value> {
    let (target, name) = match target {
        Expression::Member(target, name) => (target, name.as_str()),
        Expression::Name(name) if name == "credentials" => {
            return refuse("credentials() has no value: Synapse keeps no credentials")
        }
        Expression::Name(name) => return refuse(format!("{name}() gives a value of Jenkins, which is not supported")),
        _ => return refuse("scripted code is not supported"),
    };

    let value = resolve(translator, target, context)?;

    let other = match args.first() {
        Some(argument) => resolve(translator, &argument.value, context)?,
        None => Json::Null.into(),
    };

    let (Value::Json(value), Value::Json(other)) = (value, other) else {
        return refuse(format!("{name}() of a value that is known only while the job runs"));
    };

    let (text, part) = (value.string(), other.string());

    Ok(match name {
        "trim" => trim(&text).into(),
        "toLowerCase" => text.to_lowercase().into(),
        "toUpperCase" => text.to_uppercase().into(),
        "toString" => text.into(),
        "equals" => (text == part).into(),
        "contains" => match &value {
            Json::Array(items) => items.iter().any(|item| identical(item, &other)).into(),
            _ => text.contains(&part).into(),
        },
        "startsWith" => text.starts_with(&part).into(),
        "endsWith" => text.ends_with(&part).into(),
        _ => return refuse(format!("{name}() is not supported")),
    })
}

pub fn constant(
    translator: &mut Translator,
    expression: Option<&Rc<Expression>>,
    context: &Context,
    what: &str,
) -> Result<String> {
    let Some(expression) = expression else {
        return Ok(String::new());
    };

    match resolve(translator, expression, context)? {
        Value::Json(value) => Ok(value.string()),
        Value::Dynamic(_) => refuse(format!("{what} is known only while the job runs")),
    }
}

pub fn compare(value: &Value, expected: &str) -> Value {
    match value {
        Value::Json(value) => (value.string() == expected).into(),
        Value::Dynamic(value) => flag(format!("[ {} = {} ]", value.word, quote(expected))),
    }
}
