use indexmap::{IndexMap, IndexSet};

use super::types::Job;
use crate::translation::budget::Budget;
use crate::translation::json::Json;
use crate::translation::plan::{Names, Notes, Options, Parameter};
use crate::translation::shell::Values;
use crate::translation::unsupported::{unsupported, Failure, Result};

pub struct Translator<'a> {
    pub budget: Budget,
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
}

impl<'a> Translator<'a> {
    pub fn new(options: &'a Options<'a>) -> Self {
        let budget = Budget::new("pipeline");

        Translator {
            notes: Notes::new(&budget),
            budget,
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

    pub fn gap(&self, place: &str, failure: Failure) -> Result<()> {
        let message = unsupported(failure)?;

        self.notes.gap(format!("{place}: {message}"));

        Ok(())
    }
}
