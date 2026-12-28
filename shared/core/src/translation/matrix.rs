use std::rc::Rc;

use crate::translation::budget::Budget;
use crate::translation::json::{Json, Object};
use crate::translation::unsupported::{refuse, Failure, Result};

const MAX_ROWS: usize = 65_536;
const CELL_WORK: usize = 32;

fn equal(left: &Json, right: &Json) -> bool {
    left.stringify(0) == right.stringify(0) || (left.is_primitive() && right.is_primitive() && left.string() == right.string())
}

fn fits(value: &Json, part: &Json) -> bool {
    match (value, part) {
        (Json::Object(value), Json::Object(part)) => contains(value, part),
        (_, Json::Object(_)) => false,
        _ => equal(value, part),
    }
}

fn contains(row: &Object, part: &Object) -> bool {
    part.iter().all(|(name, item)| row.get(name).is_some_and(|value| fits(value, item)))
}

pub fn matrices(value: &Json, budget: &Budget) -> Result<Vec<Rc<Object>>> {
    let Json::Object(value) = value else {
        return refuse("the matrix is not a list of values");
    };

    let mut rows = product(value, budget)?;

    if let Some(Json::Array(exclude)) = value.get("exclude") {
        budget.spend(comparisons(&rows, exclude))?;

        rows.retain(|row| !exclude.iter().any(|part| matches!(part, Json::Object(part) if contains(row, part))));
    }

    let original = rows.clone();
    let mut extra = Vec::new();

    let include = match value.get("include") {
        Some(Json::Array(include)) => include.as_slice(),
        _ => &[],
    };

    budget.spend(comparisons(&rows, include))?;

    for item in include {
        let Json::Object(item) = item else {
            continue;
        };

        let mut matched = false;

        for (row, original) in rows.iter_mut().zip(&original) {
            if !item.iter().all(|(name, part)| original.get(name).is_none_or(|value| equal(value, part))) {
                continue;
            }

            matched = true;

            for (name, part) in item.iter() {
                row.insert(name, part.clone());
            }
        }

        if !matched {
            extra.push(item.as_ref().clone());
        }
    }

    rows.extend(extra);

    if rows.is_empty() {
        return refuse("the matrix is empty");
    }

    Ok(rows.into_iter().map(Rc::new).collect())
}

fn comparisons(rows: &[Object], parts: &[Json]) -> usize {
    let parts_weight: usize = parts.iter().map(Json::weight).sum();

    rows.iter().map(|row| row.weight().saturating_mul(parts.len()).saturating_add(parts_weight)).fold(0, usize::saturating_add)
}

fn product(value: &Object, budget: &Budget) -> Result<Vec<Object>> {
    let axes: Vec<_> = value.iter().filter(|(name, _)| *name != "include" && *name != "exclude").collect();
    let mut rows = if axes.is_empty() { Vec::new() } else { vec![Object::default()] };

    for (name, items) in axes {
        let Json::Array(items) = items else {
            return refuse(format!("the matrix axis \"{name}\" is not a list"));
        };

        if rows.len().saturating_mul(items.len()) > MAX_ROWS {
            return Err(Failure::broken("the workflow makes more than 256 jobs"));
        }

        let size: usize = items.iter().map(Json::size).sum();

        for row in &rows {
            let row: usize = row.values().map(|value| value.size() + CELL_WORK).sum();

            budget.spend(row.saturating_mul(items.len()).saturating_add(size))?;
        }

        let extend = |row: &Object, item: &Json| {
            let mut row = row.clone();

            row.insert(name, item.clone());

            row
        };

        rows = rows.iter().flat_map(|row| items.iter().map(move |item| extend(row, item))).collect();
    }

    Ok(rows)
}
