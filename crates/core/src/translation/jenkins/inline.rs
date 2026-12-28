use std::rc::Rc;

use super::cells::cells_of;
use super::conditions::stage_condition;
use super::declarations::{note_tools, read_environment};
use super::sections::stage_list;
use super::steps::{run_steps, STEP_WORK};
use super::syntax::calls;
use super::translator::Translator;
use super::types::{Context, Stage};
use crate::translation::expression::condition;
use crate::translation::groovy::Call;
use crate::translation::shell::quote;
use crate::translation::unsupported::{refuse, Result};

const POST: [&str; 5] = ["always", "success", "failure", "unsuccessful", "cleanup"];

pub fn inside(translator: &mut Translator, stage: &Stage, job: usize, context: &Context) -> Result<()> {
    let Stage {
        name,
        title: place,
        sections,
    } = stage;
    let own = if context.place.starts_with("Stage") { context.clone() } else { context.at(place) };
    let when = stage_condition(translator, sections.get("when"), &own)?;
    let title = quote(&format!("Stage {name}"));

    if !when.truthy() {
        translator.push(job, format!("sy_skip {title} ''"));

        return Ok(());
    }

    translator.extend(
        job,
        [
            format!("if sy_ok && {}; then", condition(&when)),
            format!("sy_begin {title}"),
            format!("export STAGE_NAME={}", quote(name)),
        ],
    );

    if let Some(steps) = sections.get("steps") {
        run_steps(translator, steps.statements(), job, &own)?;
    } else if let Some(stages) = sections.get("stages") {
        for stage in stage_list(Some(stages), &format!("\"{name}\""))? {
            follow(translator, &stage, job, &own)?;
        }
    } else {
        let cells = cells_of(translator, stage)?;

        together(translator, &cells, job, &own)?;
    }

    run_post(translator, sections.get("post"), job, &own)?;
    translator.extend(job, ["else".into(), format!("sy_skip {title} ''"), "fi".into()]);

    Ok(())
}

fn follow(translator: &mut Translator, stage: &Stage, job: usize, context: &Context) -> Result<()> {
    let start = translator.jobs[job].body.len();

    translator.budget.spend(STEP_WORK)?;

    if let Err(failure) = nested(translator, stage, job, context) {
        translator.gap(&stage.title, failure)?;
        translator.jobs[job].body.truncate(start);
        translator.push(job, format!("sy_skip {} ''", quote(&format!("{}: not supported", stage.name))));
    }

    Ok(())
}

fn nested(translator: &mut Translator, stage: &Stage, job: usize, context: &Context) -> Result<()> {
    if stage.sections.contains_key("input") {
        return refuse("it waits for the answer of a person, which is not supported");
    }

    note_tools(translator, stage.sections.get("tools"), &stage.title);

    let context = context.at(&stage.title);
    let environment = read_environment(translator, stage.sections.get("environment"), &context)?;

    inside(translator, stage, job, &context.with(environment))
}

fn together(translator: &mut Translator, stages: &[Stage], job: usize, context: &Context) -> Result<()> {
    let mut numbers = Vec::new();

    for stage in stages {
        let number = translator.next();

        translator.extend(job, ["(".into(), format!("sy_fork {number}")]);
        follow(translator, stage, job, context)?;

        translator.extend(
            job,
            ["exit \"$sy_code\"".into(), format!(") > \"$sy_root/f/log{number}\" 2>&1 &"), format!("sy_p{number}=$!")],
        );

        numbers.push(number);
    }

    translator.notes.change(format!(
        "{}: its parallel stages share one directory, so they run together on one node. Give each one its own agent to spread them",
        context.place
    ));

    for number in numbers {
        translator.push(
            job,
            format!("sy_rc=0; wait \"$sy_p{number}\" || sy_rc=$?; cat \"$sy_root/f/log{number}\"; sy_end \"$sy_rc\" '' 0"),
        );
    }

    Ok(())
}

pub fn run_post(translator: &mut Translator, post: Option<&Rc<Call>>, job: usize, context: &Context) -> Result<()> {
    for item in post_conditions(translator, post, &context.place) {
        let test = match item.name.as_str() {
            "success" => "sy_ok",
            "failure" | "unsuccessful" => "! sy_ok",
            _ => "true",
        };

        translator.extend(job, [format!("if {test}; then"), "sy_enter".into()]);
        run_steps(translator, item.statements(), job, &context.at(format!("{}, \"{}\"", context.place, item.name)))?;
        translator.extend(job, ["sy_leave '' 0".into(), "fi".into()]);
    }

    Ok(())
}

pub fn post_conditions<'a>(translator: &Translator, post: Option<&'a Rc<Call>>, place: &str) -> Vec<&'a Rc<Call>> {
    let found: Vec<&Rc<Call>> = calls(post.map_or(&[], |post| post.statements())).collect();

    for item in found.iter().filter(|item| !POST.contains(&item.name.as_str())) {
        translator.notes.change(format!("{place}: the \"{}\" steps never run, Synapse has no such state", item.name));
    }

    POST.iter().flat_map(|name| found.iter().copied().filter(move |item| item.name == *name)).collect()
}
