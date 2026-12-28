use std::rc::Rc;

use super::sections::stage_list;
use super::syntax::{calls, needed};
use super::translator::Translator;
use super::types::{Sections, Stage};
use crate::translation::groovy::{literal, Call, Expression, Part, Statement};
use crate::translation::json::{Json, Object};
use crate::translation::matrix::matrices;
use crate::translation::unsupported::Result;

const CELL_WORK: usize = 256;
const STATEMENT_WORK: usize = 32;

struct Axis {
    name: String,
    values: Option<Vec<String>>,
    not: Option<Vec<String>>,
}

impl Axis {
    fn size(&self) -> usize {
        STATEMENT_WORK + self.values.iter().chain(&self.not).flatten().map(|value| value.len() + 1).sum::<usize>()
    }
}

pub fn cells_of(translator: &mut Translator, stage: &Stage) -> Result<Vec<Stage>> {
    if let Some(parallel) = stage.sections.get("parallel") {
        return stage_list(Some(parallel), &format!("\"{}\"", stage.name));
    }

    let block = needed(stage.sections.get("matrix"), "block")?.statements();
    let inside = |name: &str| calls(block).find(|item| item.name == name).map_or(&[][..], |item| item.statements());
    let mut axes = Object::default();

    for item in calls(inside("axes")) {
        let Axis { name, values, .. } = axis(item)?;
        let values: Vec<Json> = values.unwrap_or_default().into_iter().map(Json::from).collect();

        axes.insert(name, values.into());
    }

    let rules = |item: &Rc<Call>| calls(item.statements()).map(axis).collect::<Result<Vec<Axis>>>();
    let excludes = calls(inside("excludes")).map(rules).collect::<Result<Vec<_>>>()?;
    let mut cells = Vec::new();
    let rules: usize = excludes.iter().flatten().map(Axis::size).sum();
    let work = CELL_WORK + rules + STATEMENT_WORK * (block.len() + inside("environment").len());

    for row in matrices(&axes.into(), &translator.budget)? {
        translator.budget.spend(work)?;

        if !excluded(&row, &excludes)? {
            cells.push(cell(stage, block, &row));
        }
    }

    Ok(cells)
}

fn axis(call: &Rc<Call>) -> Result<Axis> {
    let get = |name: &str| calls(call.statements()).find(|item| item.name == name);
    let texts = |name: &str| {
        get(name).map(|item| item.args.iter().map(|item| literal(Some(&item.value))).collect::<Result<Vec<_>>>()).transpose()
    };

    Ok(Axis {
        name: literal(get("name").and_then(|item| item.first()))?,
        values: texts("values")?,
        not: texts("notValues")?,
    })
}

fn excluded(row: &Object, excludes: &[Vec<Axis>]) -> Result<bool> {
    for rules in excludes {
        let mut all = true;

        for Axis { name, values, not } in rules {
            let value = row.get(name).map_or_else(|| "undefined".to_string(), Json::string);

            all = match values {
                Some(values) => values.contains(&value),
                None => !needed(not.as_ref(), "includes")?.contains(&value),
            };

            if !all {
                break;
            }
        }

        if all {
            return Ok(true);
        }
    }

    Ok(false)
}

fn cell(stage: &Stage, block: &[Statement], row: &Object) -> Stage {
    let assign = |(name, value): (&String, &Json)| {
        let value = Rc::new(Expression::Text(vec![Part::Text(value.string())]));

        Statement::Assign {
            name: name.clone(),
            value,
            line: 0,
        }
    };

    let mut environment: Vec<Statement> = row.iter().map(assign).collect();

    let mut sections: Sections = calls(block)
        .filter(|item| item.name != "axes" && item.name != "excludes")
        .map(|item| (item.name.clone(), Rc::clone(item)))
        .collect();

    if let Some(own) = sections.get("environment") {
        environment.extend_from_slice(own.statements());
    }

    let environment = Call {
        name: "environment".into(),
        block: Some(environment),
        ..Call::default()
    };

    sections.insert("environment".into(), Rc::new(environment));

    let values: Vec<String> = row.values().map(Json::string).collect();

    Stage {
        title: format!("Stage \"{}\"", stage.name),
        name: format!("{} ({})", stage.name, values.join(", ")),
        sections,
    }
}
