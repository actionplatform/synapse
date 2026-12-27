use std::rc::Rc;

use super::syntax::{argument, calls};
use super::types::{Sections, Stage};
use crate::translation::groovy::{literal, Call, Statement};
use crate::translation::unsupported::{Failure, Result};

pub const PIPELINE: [&str; 9] =
    ["agent", "stages", "environment", "options", "parameters", "triggers", "tools", "post", "libraries"];

const MAX_NAME: usize = 4096;

const STAGE: [&str; 12] =
    ["agent", "stages", "steps", "parallel", "matrix", "environment", "options", "tools", "post", "when", "input", "failFast"];

pub fn read_sections(block: &[Statement], allowed: &[&str], place: &str) -> Result<Sections> {
    let mut found = Sections::new();

    for item in block {
        match item.call() {
            Some(call) if allowed.contains(&call.name.as_str()) => found.insert(call.name.clone(), Rc::clone(call)),
            Some(call) => return Err(Failure::at(format!("\"{}\" is not a section of {place}", call.name), call.line)),
            None => return Err(Failure::at(format!("this code is not a section of {place}"), item.line())),
        };
    }

    Ok(found)
}

fn read_stage(call: &Call) -> Result<Stage> {
    let name = literal(argument(&call.args, "name"))?;

    if name.len() > MAX_NAME {
        return Err(Failure::at("the name of a stage is too long", call.line));
    }

    let sections = read_sections(call.statements(), &STAGE, &format!("the stage \"{name}\""))?;

    Ok(Stage {
        title: format!("Stage \"{name}\""),
        name,
        sections,
    })
}

pub fn stage_list(section: Option<&Rc<Call>>, place: &str) -> Result<Vec<Stage>> {
    let block = section.map_or(&[][..], |section| section.statements());

    let read = |item: &Statement| match item.call().filter(|call| call.name == "stage") {
        Some(call) => read_stage(call),
        None => Err(Failure::at(format!("only stages are allowed in {place}"), item.line())),
    };

    block.iter().map(read).collect()
}

pub fn owns_agent(stage: &Stage) -> Result<bool> {
    let cells = stage.sections.get("matrix");

    if stage.sections.contains_key("agent")
        || cells.is_some_and(|cells| calls(cells.statements()).any(|item| item.name == "agent"))
    {
        return Ok(true);
    }

    for child in children(stage)? {
        if owns_agent(&child)? {
            return Ok(true);
        }
    }

    Ok(false)
}

pub fn children(stage: &Stage) -> Result<Vec<Stage>> {
    let sections = &stage.sections;

    let inner = match sections.get("matrix") {
        Some(matrix) => calls(matrix.statements()).find(|item| item.name == "stages"),
        None => sections.get("parallel").or_else(|| sections.get("stages")),
    };

    stage_list(inner, &format!("\"{}\"", stage.name))
}
