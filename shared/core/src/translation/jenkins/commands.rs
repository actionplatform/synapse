use super::jobs::{clone, workspace_path};
use super::syntax::{argument, join, named, needed};
use super::translator::Translator;
use super::types::Context;
use super::values::{constant, resolve};
use crate::translation::groovy::{Call, Expression};
use crate::translation::json::Json;
use crate::translation::script::{exportable, script_lines, CMD, PLAIN_BASH, POWERSHELL};
use crate::translation::shell::Value;
use crate::translation::text::{is_space, trim};
use crate::translation::unsupported::{refuse, Result};

pattern!(SHEBANG, "^", space!(), r"*#![^\n\r\x{2028}\x{2029}]*(?-u:\b)(bash|python3?|perl|ruby|node)(?-u:\b)");

fn single(translator: &mut Translator, job: usize, lines: Vec<String>) {
    let body = &mut translator.jobs[job].body;

    body.extend(["if sy_ok; then".into(), "sy_rc=0".into()]);
    body.extend(lines);
    body.extend([r#"sy_end "$sy_rc" "" 0"#.into(), "fi".into()]);
}

pub fn checkout_scm(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    if !matches!(call.first().map(AsRef::as_ref), Some(Expression::Name(name)) if name == "scm") {
        return refuse("only \"checkout scm\" is supported");
    }

    let options = translator.options;

    translator.code = true;

    if trim(&options.repository).is_empty() {
        return refuse("fill in the repository to check out the code");
    }

    let line = clone(&options.repository, &options.reference, true, &context.directory);

    single(translator, job, vec![format!("{line} || sy_rc=$?")]);

    Ok(())
}

pub fn git(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    let url = constant(translator, argument(&call.args, "url"), context, "the repository")?;
    let branch = constant(translator, named(&call.args, "branch"), context, "the branch")?;

    if named(&call.args, "credentialsId").is_some() {
        translator.notes.change(format!("{}: the credentials of \"git\" are not used, the node uses its own", context.place));
    }

    let line = clone(&url, &branch, false, &context.directory);

    single(translator, job, vec![format!("{line} || sy_rc=$?")]);

    Ok(())
}

pub fn write_file(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    let file = constant(translator, named(&call.args, "file"), context, "the file")?;
    let file = workspace_path(&join(&context.directory, &file));
    let text = resolve(translator, needed(named(&call.args, "text"), "kind")?, context)?;

    single(translator, job, vec![format!("printf '%s' {} > {file} || sy_rc=$?", text.word())]);

    Ok(())
}

pub fn script_step(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    let Call { name, args, .. } = call;

    if named(args, "returnStdout").is_some() || named(args, "returnStatus").is_some() {
        return refuse(format!("\"{name}\" that returns a value is scripted code, which is not supported"));
    }

    let Some(source) = argument(args, "script") else {
        return refuse(format!("\"{name}\" has no script"));
    };

    let body = resolve(translator, source, context)?;
    let local = exportable(&context.local.borrow());
    let place = workspace_path(&context.directory);

    translator.budget.spend(local.iter().map(String::len).sum())?;

    let lines = match name.as_str() {
        "sh" => {
            let shebang = match &body {
                Value::Json(Json::String(text)) => SHEBANG.captures(text).map(|found| found[1].to_string()),
                _ => None,
            };

            translator.jobs[job].scripts.push(match &body {
                Value::Json(value) => value.string(),
                Value::Dynamic(value) => value.word.clone(),
            });

            match (shebang.as_deref(), &body) {
                (Some("bash"), Value::Json(Json::String(text))) => {
                    let text: Value = text.trim_start_matches(is_space).into();

                    script_lines("step.sh", &text.word(), &local, &place, PLAIN_BASH)
                }
                (shebang, _) => {
                    let run = format!("exec {} \"$RUNNER_TEMP/step.sh\"", shebang.unwrap_or("sh -xe"));

                    script_lines("step.sh", &body.word(), &local, &place, &run)
                }
            }
        }
        "bat" => {
            translator.jobs[job].windows = true;

            script_lines("step", &body.word(), &local, &place, CMD)
        }
        _ => {
            translator.jobs[job].windows |= name == "powershell";

            script_lines("step.ps1", &body.word(), &local, &place, POWERSHELL)
        }
    };

    single(translator, job, lines);

    Ok(())
}
