use std::rc::Rc;

use super::blocks::{catch_error, in_directory, retry, with_environment};
use super::commands::{checkout_scm, git, script_step, write_file};
use super::jobs::workspace_path;
use super::syntax::{argument, minutes, named, needed, round};
use super::translator::Translator;
use super::types::Context;
use super::values::{constant, resolve};
use crate::translation::groovy::{Branch, Call, Expression, Statement};
use crate::translation::json::{number_text, parse_number};
use crate::translation::shell::{quote, variable, Value};
use crate::translation::unsupported::{refuse, Result};

pub const STEP_WORK: usize = 64;

const WRAPPERS: [&str; 6] = ["script", "timestamps", "ansiColor", "timeout", "wrap", "lock"];

pub fn run_steps(translator: &mut Translator, statements: &[Statement], job: usize, context: &Context) -> Result<()> {
    for item in statements {
        let start = translator.jobs[job].body.len();

        translator.budget.spend(STEP_WORK + context.place.len() + context.directory.len())?;

        if let Err(failure) = run_step(translator, item, job, context) {
            translator.gap(&format!("{}, line {}", context.place, item.line()), failure)?;
            translator.jobs[job].body.truncate(start);
            translator.push(job, format!("sy_skip {} ''", quote(&format!("{}: not supported", title(item)))));
        }
    }

    Ok(())
}

fn title(item: &Statement) -> &str {
    match item {
        Statement::Call(call) if call.name.is_empty() => "expression",
        Statement::Call(call) => &call.name,
        Statement::Assign { name, .. } => name,
        Statement::If { .. } => "if",
    }
}

fn run_step(translator: &mut Translator, item: &Statement, job: usize, context: &Context) -> Result<()> {
    match item {
        Statement::Call(call) => run_call(translator, call, job, context),
        Statement::Assign { name, value, .. } => assign(translator, name, value, job, context),
        Statement::If { branch, .. } => run_branch(translator, branch, job, context),
    }
}

fn run_call(translator: &mut Translator, call: &Call, job: usize, context: &Context) -> Result<()> {
    let Call {
        name,
        args,
        block,
        broken,
        ..
    } = call;

    if let Some(broken) = broken {
        return refuse(format!("scripted code is not supported ({broken})"));
    }

    if let (Some(block), true) = (block, WRAPPERS.contains(&name.as_str())) {
        if name == "timeout" || name == "lock" {
            translator.notes.change(format!("The step \"{name}\" has no effect, its content runs"));
        }

        return run_steps(translator, block, job, context);
    }

    match name.as_str() {
        "sh" | "bat" | "powershell" | "pwsh" => script_step(translator, call, job, context),
        "echo" | "error" => {
            let text = resolve(translator, needed(argument(args, "message"), "kind")?, context)?.word();

            translator.push(
                job,
                if name == "echo" {
                    format!("sy_ok && printf '%s\\n' {text}")
                } else {
                    format!("sy_ok && {{ printf '%s\\n' {text}; sy_code=1; }}")
                },
            );

            Ok(())
        }
        "sleep" => {
            let time = parse_number(&constant(translator, argument(args, "time"), context, "the time")?);
            let unit = constant(translator, named(args, "unit"), context, "the unit")?;
            let seconds = round(time * minutes(&unit).unwrap_or(1.0 / 60.0) * 60.0);

            translator.push(job, format!("sy_ok && sleep {}", number_text(seconds)));

            Ok(())
        }
        "checkout" => checkout_scm(translator, call, job, context),
        "git" => git(translator, call, job, context),
        "dir" => in_directory(translator, call, job, context),
        "withEnv" => with_environment(translator, call, job, context),
        "retry" => retry(translator, call, job, context),
        "catchError" | "warnError" => catch_error(translator, call, job, context),
        "writeFile" => write_file(translator, call, job, context),
        "deleteDir" | "cleanWs" => {
            let place = workspace_path(if name == "cleanWs" { "" } else { &context.directory });

            translator.push(job, format!("(cd {place} && rm -rf ./* ./.[!.]*)"));

            Ok(())
        }
        "" => refuse("scripted code is not supported"),
        _ => refuse(format!("the step \"{name}\" is not supported")),
    }
}

fn assign(translator: &mut Translator, name: &str, value: &Rc<Expression>, job: usize, context: &Context) -> Result<()> {
    let value = resolve(translator, value, context)?;

    if let Some(name) = name.strip_prefix("env.") {
        translator.push(job, format!("export {name}={}", value.word()));
        context.local.borrow_mut().insert(name.to_string(), variable(name));
    } else {
        translator.globals.insert(name.to_string(), value);
    }

    Ok(())
}

fn run_branch(translator: &mut Translator, branch: &Branch, job: usize, context: &Context) -> Result<()> {
    let Branch { test, yes, no } = branch;

    let test = match resolve(translator, test, context)? {
        Value::Json(test) => return run_steps(translator, if test.truthy() { yes } else { no }, job, context),
        Value::Dynamic(test) => test.test,
    };

    translator.extend(job, [format!("if {test}; then"), ":".into()]);
    run_steps(translator, yes, job, context)?;
    translator.extend(job, ["else".into(), ":".into()]);
    run_steps(translator, no, job, context)?;
    translator.push(job, "fi");

    Ok(())
}
