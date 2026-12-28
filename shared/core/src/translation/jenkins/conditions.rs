use std::rc::Rc;

use super::syntax::{argument, calls, named, needed};
use super::translator::Translator;
use super::types::Context;
use super::values::{compare, constant, lookup_name, negate, resolve};
use crate::translation::expression::flag;
use crate::translation::groovy::{Call, Expression, Statement};
use crate::translation::shell::Value;
use crate::translation::unsupported::{refuse, Result};

pub fn stage_condition(translator: &mut Translator, section: Option<&Rc<Call>>, context: &Context) -> Result<Value> {
    match section {
        Some(section) => evaluate_tests(translator, section.statements(), context, true),
        None => Ok(true.into()),
    }
}

fn evaluate_tests(translator: &mut Translator, statements: &[Statement], context: &Context, every: bool) -> Result<Value> {
    let mut decided = false;
    let mut open = Vec::new();

    for item in calls(statements) {
        match evaluate_test(translator, item, context, every)? {
            Value::Dynamic(value) => open.push(value.test),
            Value::Json(value) => decided |= value.truthy() != every,
        }
    }

    if decided {
        return Ok((!every).into());
    }

    if open.is_empty() {
        return Ok(every.into());
    }

    Ok(flag(format!("{{ {}; }}", open.join(if every { " && " } else { " || " }))))
}

fn evaluate_test(translator: &mut Translator, item: &Call, context: &Context, every: bool) -> Result<Value> {
    let args = &item.args;

    match item.name.as_str() {
        "allOf" => evaluate_tests(translator, item.statements(), context, true),
        "anyOf" => evaluate_tests(translator, item.statements(), context, false),
        "not" => Ok(negate(evaluate_tests(translator, item.statements(), context, true)?)),
        "branch" => {
            translator.code = true;

            let pattern = constant(translator, argument(args, "pattern"), context, "the branch")?;
            let reference = &translator.options.reference;

            if reference.is_empty() {
                translator
                    .notes
                    .change(format!("{} is skipped: it needs the branch \"{pattern}\", fill in the branch", context.place));
            }

            translator.budget.spend(pattern.len() + reference.len())?;

            Ok(fits(&pattern, reference.strip_prefix("refs/heads/").unwrap_or(reference)).into())
        }
        "environment" => {
            let name = constant(translator, named(args, "name"), context, "the name")?;
            let value = constant(translator, named(args, "value"), context, "the value")?;

            Ok(compare(&lookup_name(translator, &name, context, false)?, &value))
        }
        "equals" => {
            let actual = resolve(translator, needed(named(args, "actual"), "kind")?, context)?;
            let expected = constant(translator, named(args, "expected"), context, "the value")?;

            Ok(compare(&actual, &expected))
        }
        "expression" => evaluate_expression(translator, item, context),
        "beforeAgent" | "beforeInput" | "beforeOptions" => Ok(every.into()),
        name => refuse(format!("the condition \"{name}\" is not supported")),
    }
}

fn fits(pattern: &str, text: &str) -> bool {
    let Some((first, rest)) = pattern.split_once('*') else {
        return pattern == text;
    };

    let (middle, last) = rest.rsplit_once('*').unwrap_or(("", rest));

    let Some(mut text) = text.strip_prefix(first).and_then(|text| text.strip_suffix(last)) else {
        return false;
    };

    for part in middle.split('*') {
        let Some((_, next)) = text.split_once(part) else {
            return false;
        };

        text = next;
    }

    true
}

fn evaluate_expression(translator: &mut Translator, item: &Call, context: &Context) -> Result<Value> {
    let only = match (&item.broken, item.statements()) {
        (Some(broken), _) => return refuse(format!("its condition is scripted code ({broken})")),
        (None, [Statement::Call(only)]) => only,
        _ => return refuse("its condition is scripted code"),
    };

    if let (true, Some(value)) = (only.name == "return" || only.name.is_empty(), only.first()) {
        return resolve(translator, value, context);
    }

    let mut names = only.name.split('.').map(str::to_string);
    let first = Expression::Name(names.next().unwrap_or_default());
    let target = names.fold(first, |target, name| Expression::Member(Rc::new(target), name));

    if only.args.is_empty() {
        resolve(translator, &target, context)
    } else {
        resolve(translator, &Expression::Call(Rc::new(target), only.args.clone()), context)
    }
}
