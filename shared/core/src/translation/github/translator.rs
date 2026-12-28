use std::collections::HashMap;

use indexmap::IndexSet;

use super::types::{Doc, Source};
use crate::translation::budget::Budget;
use crate::translation::plan::{Entry, Names, Notes, Options, Stage, When};
use crate::translation::text::trim;
use crate::translation::unsupported::{Failure, Result};

pub const MAX_DEPTH: usize = 8;

const MAX_PLACE: usize = 4096;

pub struct Translator<'a> {
    pub budget: Budget,
    pub notes: Notes,
    pub names: Names,
    pub stages: Vec<Entry>,
    pub sources: IndexSet<String>,
    pub checkout: bool,
    pub options: &'a Options<'a>,
    pub root: Source,
    pub workflow: String,
    pub files: HashMap<[String; 3], Option<String>>,
}

impl<'a> Translator<'a> {
    pub fn new(options: &'a Options<'a>, workflow: String) -> Self {
        let budget = Budget::new("workflow");

        Translator {
            notes: Notes::new(&budget),
            budget,
            names: Names::default(),
            stages: Vec::new(),
            sources: IndexSet::new(),
            checkout: false,
            options,
            root: Source {
                repository: trim(&options.repository).to_string(),
                reference: trim(&options.reference).to_string(),
            },
            workflow,
            files: HashMap::new(),
        }
    }

    pub fn idle(&mut self, name: &str, label: &str, summary: &str, needs: &[String], groups: Vec<String>) {
        let stage = Stage {
            shards: 1,
            memory_mb: 0,
            command: "true".into(),
            needs: needs.to_vec(),
            runs_on: Vec::new(),
            image: String::new(),
            timeout_secs: Some(60),
            when: When::Never,
            optional: None,
            label: label.to_string(),
            summary: summary.to_string(),
            groups,
            reports: None,
        };

        self.stages.push((name.to_string(), stage));
    }
}

pub fn check_place(place: &str) -> Result<()> {
    if place.len() > MAX_PLACE {
        return Err(Failure::broken("the name of a job or a step is too long"));
    }

    Ok(())
}

pub fn check_keys(translator: &Translator, value: &Doc, allowed: &[&str], ignored: &[&str], place: &str) {
    for name in value.keys() {
        let name = name.as_str();

        if name == "environment" && ignored.contains(&name) {
            translator.notes.change(format!("{place}: the rules and secrets of its environment are not applied"));
        } else if ignored.contains(&name) {
            translator.notes.change(format!("\"{name}\" has no effect here"));
        } else if !allowed.contains(&name) {
            translator.notes.change(format!("{place}: the key \"{name}\" is not supported and has no effect"));
        }
    }
}
