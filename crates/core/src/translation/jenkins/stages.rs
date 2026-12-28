use std::rc::Rc;

use super::agent::read_agent;
use super::cells::cells_of;
use super::conditions::stage_condition;
use super::declarations::{note_tools, read_environment};
use super::inline::{inside, post_conditions};
use super::jobs::open_job;
use super::sections::{children, owns_agent, stage_list};
use super::steps::{run_steps, STEP_WORK};
use super::translator::Translator;
use super::types::{Context, Stage, Workspace};
use crate::translation::groovy::Call;
use crate::translation::plan::When;
use crate::translation::shell::{quote, Value};
use crate::translation::unsupported::{refuse, Result};

type Needs = Vec<String>;

pub fn arrange(
    translator: &mut Translator,
    stages: &[Stage],
    workspace: &mut Workspace,
    needs: Needs,
    context: &Context,
    guards: &[Value],
) -> Result<Needs> {
    let mut current = needs;

    for stage in stages {
        let count = translator.jobs.len();

        translator.budget.spend(STEP_WORK)?;

        match place_stage(translator, stage, workspace, &current, &context.at(&stage.title), guards) {
            Ok(ends) => current = ends,
            Err(failure) => {
                translator.gap(&stage.title, failure)?;
                translator.jobs.truncate(count.max(workspace.job.map_or(0, |job| job + 1)));

                if let Some(job) = workspace.job {
                    translator.push(job, format!("sy_skip {} ''", quote(&format!("{}: not supported", stage.name))));
                }
            }
        }
    }

    Ok(current)
}

fn place_stage(
    translator: &mut Translator,
    stage: &Stage,
    outer: &mut Workspace,
    needs: &[String],
    context: &Context,
    guards: &[Value],
) -> Result<Needs> {
    let sections = &stage.sections;
    let cells = sections.contains_key("parallel") || sections.contains_key("matrix");
    let nested = sections.contains_key("stages");

    if sections.contains_key("input") {
        return refuse("it waits for the answer of a person, which is not supported");
    }

    note_tools(translator, sections.get("tools"), &context.place);

    if sections.contains_key("options") {
        translator.notes.change(format!("{}: its options have no effect", context.place));
    }

    let environment = read_environment(translator, sections.get("environment"), context)?;
    let inner = context.with(environment);

    let agent = match sections.get("agent") {
        Some(own) => read_agent(translator, own, &inner, outer.agent.clone())?,
        None => None,
    };

    if !sections.contains_key("steps") && !cells && !nested {
        return refuse("it has no steps");
    }

    let mut fresh;

    let workspace = if agent.is_some() {
        outer.job = None;
        fresh = Workspace::new(agent);

        &mut fresh
    } else {
        outer
    };

    if (cells || nested) && is_spread(stage, cells)? {
        return spread(translator, stage, workspace, needs, &inner, guards);
    }

    let job = match workspace.job {
        Some(job) => job,
        None => {
            if workspace.used {
                translator
                    .notes
                    .change(format!("{} starts in a new directory: files of the stages before are not there", context.place));
            }

            let job = open_job(translator, workspace, needs, &stage.name, &inner, When::Success)?;

            workspace.job = Some(job);
            workspace.used = true;
            guard(translator, job, guards)?;

            job
        }
    };

    inside(translator, stage, job, &inner)?;
    translator.jobs[job].stages += 1;

    Ok(vec![translator.jobs[job].name.clone()])
}

fn is_spread(stage: &Stage, cells: bool) -> Result<bool> {
    let mut own = None;

    for child in children(stage)? {
        if owns_agent(&child)? {
            return Ok(true);
        }

        if cells && own.is_none() {
            own = Some(owns_agent(stage)?);
        }

        if own == Some(true) {
            return Ok(true);
        }
    }

    Ok(false)
}

fn guard(translator: &mut Translator, job: usize, guards: &[Value]) -> Result<()> {
    translator.budget.spend(guards.iter().map(Value::size).sum())?;

    let tests: Vec<&str> = guards
        .iter()
        .filter_map(|value| match value {
            Value::Dynamic(value) => Some(value.test.as_str()),
            Value::Json(_) => None,
        })
        .collect();

    if !tests.is_empty() {
        let line = format!("{{ {}; }} || {{ echo 'The condition of the stage is false'; exit 0; }}", tests.join(" && "));

        translator.jobs[job].body.insert(0, line);
    }

    Ok(())
}

fn spread(
    translator: &mut Translator,
    stage: &Stage,
    workspace: &mut Workspace,
    needs: &[String],
    context: &Context,
    guards: &[Value],
) -> Result<Needs> {
    let sections = &stage.sections;
    let when = stage_condition(translator, sections.get("when"), context)?;

    if !when.truthy() {
        return Ok(needs.to_vec());
    }

    translator.budget.spend(guards.iter().map(Value::size).sum())?;

    let mut inner = guards.to_vec();

    inner.push(when);

    let ends = if let Some(stages) = sections.get("stages") {
        let stages = stage_list(Some(stages), &format!("\"{}\"", stage.name))?;

        arrange(translator, &stages, workspace, needs.to_vec(), context, &inner)?
    } else {
        let mut ends = Vec::new();

        for cell in cells_of(translator, stage)? {
            let mut own = Workspace::new(workspace.agent.clone());

            ends.extend(arrange(translator, &[cell], &mut own, needs.to_vec(), context, &inner)?);
        }

        workspace.job = None;

        ends
    };

    after_stages(translator, sections.get("post"), workspace, &ends, context, &stage.name)?;

    Ok(ends)
}

pub fn after_stages(
    translator: &mut Translator,
    post: Option<&Rc<Call>>,
    workspace: &Workspace,
    needs: &[String],
    context: &Context,
    name: &str,
) -> Result<()> {
    for item in post_conditions(translator, post, &context.place) {
        let when = match item.name.as_str() {
            "success" => When::Success,
            "failure" | "unsuccessful" => When::Failure,
            _ => When::Always,
        };

        let job = open_job(translator, workspace, needs, &format!("{name} {}", item.name), context, when)?;
        let place = format!("{}, \"{}\"", context.place, item.name);

        translator.notes.change(format!(
            "{}: the \"{}\" steps run in a new directory, files of the stages are not there",
            context.place, item.name
        ));

        run_steps(translator, item.statements(), job, &context.at(place))?;
    }

    Ok(())
}
