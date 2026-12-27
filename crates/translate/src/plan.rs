use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use indexmap::IndexMap;
use serde::Serialize;

use crate::budget::Budget;
use crate::text::is_word;
use crate::unsupported::Failure;

pattern!(LINUX, r"(?m)(?:^|[;&|(]|", space!(), r")(?:sudo|apt|apt-get|dpkg|snap|systemctl|dnf|yum)", space!());
pattern!(DOCKER, r"(?m)(?:^|[;&|(]|", space!(), r")(?:docker|docker-compose)", space!());

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    Success,
    Failure,
    Always,
    Never,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stage {
    pub shards: u32,
    pub memory_mb: u64,
    pub command: String,
    pub needs: Vec<String>,
    pub runs_on: Vec<String>,
    pub image: String,
    pub timeout_secs: Option<u64>,
    pub when: When,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optional: Option<bool>,
    pub label: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reports: Option<bool>,
}

pub type Entry = (String, Stage);

#[derive(Clone, Debug, Serialize)]
pub struct Problem {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Gap,
    Change,
}

#[derive(Clone, Debug, Serialize)]
pub struct Note {
    pub level: Level,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    String,
    Boolean,
    Choice,
}

#[derive(Clone, Debug, Serialize)]
pub struct Parameter {
    pub name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub options: Vec<String>,
    pub value: String,
    pub required: bool,
}

pub type Read<'a> = &'a dyn Fn(&str, &str, &str) -> Result<Option<String>, String>;

pub struct Options<'a> {
    pub repository: String,
    pub reference: String,
    pub inputs: HashMap<String, String>,
    pub read: Read<'a>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Plan {
    pub stages: Vec<Entry>,
    pub notes: Vec<Note>,
    pub parameters: Vec<Parameter>,
    pub sources: Vec<String>,
    pub checkout: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Translation {
    pub plan: Plan,
    pub problem: Option<Problem>,
}

impl From<Result<Plan, Failure>> for Translation {
    fn from(result: Result<Plan, Failure>) -> Self {
        let plain = |message| Problem {
            message,
            line: None,
            column: None,
        };

        match result {
            Ok(plan) => {
                let runnable = plan.stages.iter().any(|(_, stage)| stage.when != When::Never);
                let problem = (!runnable).then(|| plain("Nothing here can run on the cluster".into()));

                Translation { plan, problem }
            }
            Err(Failure::Unsupported(message)) => Translation {
                plan: Plan::default(),
                problem: Some(plain(message)),
            },
            Err(Failure::Broken {
                message,
                line,
                column,
            }) => Translation {
                plan: Plan::default(),
                problem: Some(Problem {
                    message,
                    line,
                    column,
                }),
            },
        }
    }
}

#[derive(Clone)]
pub struct Notes {
    found: Rc<RefCell<IndexMap<String, Level>>>,
    budget: Budget,
}

impl Notes {
    pub fn new(budget: &Budget) -> Self {
        Notes {
            found: Rc::default(),
            budget: budget.clone(),
        }
    }

    fn add(&self, message: String, level: Level) {
        if self.budget.spend(message.len()).is_ok() {
            self.found.borrow_mut().insert(message, level);
        }
    }

    pub fn gap(&self, message: impl Into<String>) {
        self.add(message.into(), Level::Gap);
    }

    pub fn change(&self, message: impl Into<String>) {
        self.add(message.into(), Level::Change);
    }

    pub fn list(&self) -> Vec<Note> {
        let mut notes: Vec<Note> = self
            .found
            .borrow()
            .iter()
            .map(|(message, level)| Note {
                level: *level,
                message: message.clone(),
            })
            .collect();

        notes.sort_by_key(|note| note.level != Level::Gap);

        notes
    }
}

#[derive(Default)]
pub struct Names(HashSet<String>);

impl Names {
    pub fn next(&mut self, text: &str) -> String {
        let mut base = String::new();

        for letter in text.chars() {
            if is_word(letter) || letter == '-' {
                base.push(letter);
            } else if !base.ends_with('\0') {
                base.push('\0');
            }
        }

        let base = base.replace('\0', "-");
        let base = base.trim_start_matches('-');
        let base = base[..base.len().min(60)].trim_end_matches('-');
        let base = if base.is_empty() { "job" } else { base };

        let mut name = base.to_string();
        let mut count = 2;

        while !self.0.insert(name.clone()) {
            name = format!("{base}-{count}");
            count += 1;
        }

        name
    }
}

pub fn tool_labels(scripts: &[String], place: &str, notes: &Notes) -> Vec<&'static str> {
    let mut labels = Vec::new();

    if scripts.iter().any(|script| LINUX.is_match(script)) {
        notes.change(format!("{place} runs only on Linux nodes: it uses sudo or a package manager of Linux"));
        labels.push("linux");
    }

    if scripts.iter().any(|script| DOCKER.is_match(script)) {
        labels.push("docker");
    }

    labels
}
