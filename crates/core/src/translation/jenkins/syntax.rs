use std::rc::Rc;

use crate::translation::groovy::{Argument, Call, Expression, Statement};
use crate::translation::script::absolute;
use crate::translation::unsupported::{Failure, Result};

pub fn minutes(unit: &str) -> Option<f64> {
    match unit {
        "SECONDS" => Some(1.0 / 60.0),
        "MINUTES" => Some(1.0),
        "HOURS" => Some(60.0),
        "DAYS" => Some(1440.0),
        _ => None,
    }
}

pub fn round(number: f64) -> f64 {
    let whole = number.floor();

    if number - whole >= 0.5 {
        whole + 1.0
    } else {
        whole
    }
}

pub fn calls(block: &[Statement]) -> impl Iterator<Item = &Rc<Call>> {
    block.iter().filter_map(Statement::call)
}

pub fn named<'a>(args: &'a [Argument], name: &str) -> Option<&'a Rc<Expression>> {
    args.iter().find(|item| item.name.as_deref() == Some(name)).map(|item| &item.value)
}

pub fn argument<'a>(args: &'a [Argument], name: &str) -> Option<&'a Rc<Expression>> {
    named(args, name)
        .or_else(|| args.iter().find(|item| item.name.as_deref().unwrap_or_default().is_empty()).map(|item| &item.value))
}

pub fn needed<T>(value: Option<T>, field: &str) -> Result<T> {
    value.ok_or_else(|| Failure::broken(format!("Cannot read properties of undefined (reading '{field}')")))
}

pub fn join(base: &str, path: &str) -> String {
    if absolute(path) || base.is_empty() {
        path.to_string()
    } else {
        format!("{base}/{path}")
    }
}
