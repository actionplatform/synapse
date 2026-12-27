use super::types::{Build, Step};
use super::values::{evaluated, known};
use crate::translation::expression::template;
use crate::translation::json::Json;
use crate::translation::script::{absolute, script_lines, CMD, PLAIN_BASH, POWERSHELL};
use crate::translation::shell::{concat, quote, Value};
use crate::translation::unsupported::{refuse, Result};

const STOP_ON_ERROR: &str = "$ErrorActionPreference = 'stop'\n";
const EXIT_CODE: &str = "\nif ((Test-Path -LiteralPath variable:\\LASTEXITCODE)) { exit $LASTEXITCODE }";

pub fn run_script(step: &Step, build: &mut Build) -> Result<()> {
    let Step {
        raw,
        scope,
        contexts,
        functions,
        ..
    } = step;
    let text = raw.get("run").map(Json::string).unwrap_or_default().replace("\r\n", "\n");
    let script = template(&text, contexts, functions)?;
    let shell = raw.some("shell").or(scope.defaults.shell.as_ref());
    let mut shell = known(evaluated(shell, contexts, functions)?, "the shell")?.string();
    let directory = evaluated(raw.some("working-directory").or(scope.defaults.directory.as_ref()), contexts, functions)?;

    if shell.is_empty() && build.windows {
        shell = "pwsh".into();
    }

    let source = match &script {
        Value::Json(Json::String(script)) => script.clone(),
        _ => text,
    };

    let opens = source.contains("GITHUB_ENV");

    build.scripts.push(source);

    let directory = place(&directory);
    let (file, line, script) = command(&shell, script)?;

    step.settle(build, script_lines(file, &script.word(), &step.exported, &directory, &line));
    build.open.set(build.open.get() || opens);

    Ok(())
}

fn place(directory: &Value) -> String {
    let directory = match directory {
        Value::Dynamic(directory) => return directory.word.clone(),
        Value::Json(directory) => directory.string(),
    };

    if absolute(&directory) {
        quote(&directory)
    } else if directory.is_empty() {
        "\"$GITHUB_WORKSPACE\"".to_string()
    } else {
        format!("\"$GITHUB_WORKSPACE\"/{}", quote(&directory))
    }
}

fn command(shell: &str, script: Value) -> Result<(&'static str, String, Value)> {
    let (file, line, script) = match shell {
        "" => ("step.sh", PLAIN_BASH, script),
        "bash" => ("step.sh", r#"sy_bash "$RUNNER_TEMP/step.sh" strict"#, script),
        "sh" => ("step.sh", r#"exec sh -e "$RUNNER_TEMP/step.sh""#, script),
        "python" => ("step.py", r#"exec python "$RUNNER_TEMP/step.py""#, script),
        "cmd" => ("step", CMD, concat(vec!["@echo off\n".into(), script])),
        "pwsh" | "powershell" => ("step.ps1", POWERSHELL, concat(vec![STOP_ON_ERROR.into(), script, EXIT_CODE.into()])),
        shell if shell.contains("{0}") => return Ok(("step.sh", shell.replace("{0}", "\"$RUNNER_TEMP/step.sh\""), script)),
        shell => return refuse(format!("the shell \"{shell}\" is not supported")),
    };

    Ok((file, line.to_string(), script))
}
