use super::jobs::workspace_path;
use super::steps::run_steps;
use super::syntax::{argument, join, named};
use super::translator::Translator;
use super::types::Context;
use super::values::{constant, resolve_parts};
use crate::translation::groovy::{Call, Expression, Part};
use crate::translation::json::{number_text, parse_number};
use crate::translation::shell::{is_identifier, size_of};
use crate::translation::unsupported::{refuse, Result};

pub fn in_directory(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    let path = constant(translator, argument(&call.args, "path"), context, "the directory")?;
    let directory = join(&context.directory, &path);

    translator.push(job, format!("mkdir -p {}", workspace_path(&directory)));

    run_steps(
        translator,
        call.statements(),
        job,
        &Context {
            directory,
            ..context.clone()
        },
    )
}

pub fn with_environment(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    translator.budget.spend(size_of(&context.local.borrow()))?;

    let inner = context.with(Default::default());

    let items = match call.first().map(AsRef::as_ref) {
        Some(Expression::List(items)) => items.as_slice(),
        _ => &[],
    };

    for item in items {
        let Expression::Text(parts) = item.value.as_ref() else {
            return refuse("withEnv takes a list of 'NAME=value'");
        };

        let (name, rest) = match parts.first() {
            Some(Part::Text(text)) => text.split_once('=').unwrap_or_default(),
            _ => ("", ""),
        };

        if !is_identifier(name) {
            return refuse("withEnv takes a list of 'NAME=value'");
        }

        let value = resolve_parts(translator, Some(rest), &parts[1..], &inner)?;

        inner.local.borrow_mut().insert(name.to_string(), value);
    }

    run_steps(translator, call.statements(), job, &inner)
}

pub fn retry(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    let times = parse_number(&constant(translator, argument(&call.args, "count"), context, "the number of tries")?);
    let number = translator.next();

    translator.extend(
        job,
        ["if sy_ok; then".into(), format!("sy_try{number}={}", number_text(times)), "while :; do".into(), "sy_code=0".into()],
    );

    run_steps(translator, call.statements(), job, context)?;

    translator.extend(
        job,
        [
            format!("sy_try{number}=$((sy_try{number} - 1))"),
            format!("if sy_ok || [ \"$sy_try{number}\" -le 0 ]; then break; fi"),
            "echo 'Trying again'".into(),
            "done".into(),
            "fi".into(),
        ],
    );

    Ok(())
}

pub fn catch_error(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    let result = constant(translator, named(&call.args, "buildResult"), context, "the result")?;
    let failed = result == "FAILURE" || (result.is_empty() && call.name != "warnError");

    translator.extend(job, ["if sy_ok; then".into(), "sy_enter".into()]);
    run_steps(translator, call.statements(), job, context)?;
    translator.extend(job, [format!("sy_leave '' {}", u8::from(!failed)), "fi".into()]);

    Ok(())
}
