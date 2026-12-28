use std::rc::Rc;

use super::agent::read_agent;
use super::declarations::{note_tools, read_environment};
use super::inline::run_post;
use super::jobs::job_entry;
use super::sections::{read_sections, stage_list, PIPELINE};
use super::settings::read_settings;
use super::stages::{after_stages, arrange};
use super::translator::Translator;
use super::types::{Agent, Context, Workspace};
use super::values::resolve;
use crate::translation::groovy::Statement;
use crate::translation::plan::Plan;
use crate::translation::text::{code_units, trim};
use crate::translation::unsupported::{refuse, Failure, Result};

const ONLY_DECLARATIVE: &str = "only declarative pipelines are supported: a Jenkinsfile with pipeline { } at the top";

pub fn run_pipeline(mut translator: Translator, statements: &[Statement]) -> Result<Plan> {
    let found = statements
        .iter()
        .enumerate()
        .find_map(|(index, item)| Some((index, item.call().filter(|call| call.name == "pipeline")?)));

    let Some((position, pipeline)) = found else {
        return Err(Failure::at(ONLY_DECLARATIVE, statements.first().map_or(1, Statement::line)));
    };

    let mut context = Context::default().at("The pipeline");

    for (index, item) in statements.iter().enumerate().filter(|(index, _)| *index != position) {
        let side = if index < position { "before" } else { "after" };

        if let Err(failure) = read_global(&mut translator, item, side, &context) {
            translator.gap(&format!("Line {}", item.line()), failure)?;
        }
    }

    let sections = read_sections(pipeline.statements(), &PIPELINE, "the pipeline")?;

    read_settings(&mut translator, &sections, &context)?;
    note_tools(&translator, sections.get("tools"), "The pipeline");
    context.env = Rc::new(read_environment(&mut translator, sections.get("environment"), &context)?);

    let Some(agent) = sections.get("agent") else {
        return Err(Failure::at("the pipeline has no agent", pipeline.line));
    };

    if translator.checkout && trim(&translator.options.repository).is_empty() {
        translator.notes.change("No code is checked out: fill in the repository to get what Jenkins checks out by itself");
    }

    let mut workspace = Workspace::new(read_agent(&mut translator, agent, &context, Some(Agent::default()))?);
    let stages = stage_list(sections.get("stages"), "stages")?;

    if stages.is_empty() {
        return Err(Failure::at("the pipeline has no stages", pipeline.line));
    }

    let ends = arrange(&mut translator, &stages, &mut workspace, Vec::new(), &context, &[])?;
    let post = sections.get("post");

    match workspace.job {
        Some(job) if translator.jobs.len() == 1 => run_post(&mut translator, post, job, &context)?,
        _ => after_stages(&mut translator, post, &workspace, &ends, &context, "Pipeline")?,
    }

    translator.budget.spend(0)?;

    let stages = std::mem::take(&mut translator.jobs).into_iter().map(|job| job_entry(&translator, job)).collect();
    let mut sources: Vec<String> = translator.sources.into_iter().collect();

    sources.sort_by(|left, right| code_units(left, right));

    Ok(Plan {
        stages,
        notes: translator.notes.list(),
        parameters: translator.parameters,
        sources,
        checkout: translator.code,
    })
}

fn read_global(translator: &mut Translator, item: &Statement, side: &str, context: &Context) -> Result<()> {
    let Statement::Assign { name, value, .. } = item else {
        return refuse(format!("code {side} pipeline {{ }} is scripted, which is not supported"));
    };

    let value = resolve(translator, value, context)?;

    translator.globals.insert(name.clone(), value);

    Ok(())
}
