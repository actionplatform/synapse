mod composite;
mod condition;
mod container;
mod contexts;
mod docker;
mod files;
mod inputs;
mod javascript;
mod job;
mod jobs;
mod keys;
mod parameters;
mod reusable;
mod run;
mod steps;
mod translator;
mod types;
mod uses;
mod values;
mod variables;

use crate::json::Json;
use crate::plan::{Kind, Options, Plan, Problem, Translation, When};
use crate::shell::Values;
use crate::text::code_units;
use crate::unsupported::{Failure, Result};
use crate::yaml;
use jobs::run_jobs;
use keys::{IGNORED_WORKFLOW_KEYS, WORKFLOW_KEYS};
use parameters::parameters;
use translator::{check_keys, Translator};
use types::Flow;
use values::record;

pattern!(
    USES_CODE,
    r"(?-u:\b)github\.(?:ref|ref_name|repository|repository_owner|event\.repository)(?-u:\b)|(?-u:\b)GITHUB_(?:REF|REPOSITORY)"
);

pub fn translate_github(text: &str, options: &Options) -> Translation {
    match plan(text, options) {
        Ok(plan) => {
            let runnable = plan.stages.iter().any(|(_, stage)| stage.when != When::Never);
            let problem = (!runnable).then(|| Problem { message: "Nothing here can run on the cluster".into(), line: None, column: None });

            Translation { plan, problem }
        }
        Err(failure) => Translation { plan: Plan::default(), problem: Some(problem(failure)) },
    }
}

fn problem(failure: Failure) -> Problem {
    match failure {
        Failure::Unsupported(message) => Problem { message, line: None, column: None },
        Failure::Broken { message, line, column } => {
            let message = message.split('\n').next().unwrap_or_default().to_string();

            Problem { message, line, column }
        }
    }
}

pub fn plan(text: &str, options: &Options) -> Result<Plan> {
    let doc = record(Some(&yaml::parse(text)?));
    let mut translator = Translator::new(options, doc.some("name").map_or_else(|| "workflow".to_string(), Json::string));
    let fields = parameters(&doc);
    let mut inputs = Values::new();

    for field in &fields {
        let value = options.inputs.get(&field.name).unwrap_or(&field.value);

        let input = if field.kind == Kind::Boolean { (value == "true").into() } else { value.as_str().into() };

        inputs.insert(field.name.clone(), input);

        if field.required && value.is_empty() {
            translator.notes.change(format!("The required input \"{}\" is empty", field.name));
        }
    }

    check_keys(&translator, &doc, WORKFLOW_KEYS, IGNORED_WORKFLOW_KEYS, "The workflow");

    let flow = Flow {
        source: translator.root.clone(),
        inputs,
        prefix: String::new(),
        label: String::new(),
        needs: Vec::new(),
        when: When::Success,
        groups: Vec::new(),
        depth: 0,
    };

    run_jobs(&mut translator, &doc, &flow)?;

    for (name, source) in [("sy_setup_python", "uv and Python, from github.com/astral-sh"), ("sy_setup_node", "Node.js, from nodejs.org")] {
        let definition = format!("{name}() {{");

        if translator.stages.iter().any(|(_, stage)| stage.command.contains(&definition)) {
            translator.sources.insert(source.to_string());
        }
    }

    let mut sources: Vec<String> = translator.sources.into_iter().collect();

    sources.sort_by(|left, right| code_units(left, right));

    Ok(Plan {
        stages: translator.stages,
        notes: translator.notes.list(),
        parameters: fields,
        sources,
        checkout: translator.checkout || USES_CODE.is_match(text),
    })
}
