use indexmap::{IndexMap, IndexSet};

use super::types::Job;
use crate::json::Json;
use crate::plan::{Names, Notes, Options, Parameter};
use crate::shell::{Value, Values};
use crate::unsupported::{unsupported, Failure, Result};

const MAX_WORK: usize = 1 << 26;
const VALUE_WORK: usize = 64;

pub struct Translator<'a> {
    pub notes: Notes,
    pub names: Names,
    pub sources: IndexSet<String>,
    pub jobs: Vec<Job>,
    pub options: &'a Options<'a>,
    pub globals: Values,
    pub parameters: Vec<Parameter>,
    pub params: IndexMap<String, Json>,
    pub checkout: bool,
    pub code: bool,
    pub minutes: f64,
    pub count: usize,
    pub lists: usize,
    work: usize,
}

impl<'a> Translator<'a> {
    pub fn new(options: &'a Options<'a>) -> Self {
        Translator {
            notes: Notes::default(),
            names: Names::default(),
            sources: IndexSet::new(),
            jobs: Vec::new(),
            options,
            globals: Values::new(),
            parameters: Vec::new(),
            params: IndexMap::new(),
            checkout: true,
            code: false,
            minutes: 60.0 * 24.0,
            count: 0,
            lists: 0,
            work: 0,
        }
    }

    pub fn push(&mut self, job: usize, line: impl Into<String>) {
        self.jobs[job].body.push(line.into());
    }

    pub fn extend<const N: usize>(&mut self, job: usize, lines: [String; N]) {
        self.jobs[job].body.extend(lines);
    }

    pub fn next(&mut self) -> usize {
        self.count += 1;

        self.count
    }

    pub fn spend(&mut self, work: usize) -> Result<()> {
        self.work = self.work.saturating_add(work);

        if self.work > MAX_WORK {
            return Err(Failure::broken("the pipeline is too large"));
        }

        Ok(())
    }

    pub fn charge(&mut self, value: &Value) -> Result<()> {
        let size = match value {
            Value::Json(Json::String(text)) => text.len(),
            Value::Json(_) => 0,
            Value::Dynamic(value) => value.word.len() + value.test.len(),
        };

        self.spend(size + VALUE_WORK)
    }

    pub fn gap(&self, place: &str, failure: Failure) -> Result<()> {
        let message = unsupported(failure)?;

        self.notes.gap(format!("{place}: {message}"));

        Ok(())
    }
}
