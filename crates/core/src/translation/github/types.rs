use std::cell::{Cell, RefCell};
use std::rc::Rc;

use indexmap::IndexMap;

use crate::translation::expression::{Contexts, Functions, Lookup};
use crate::translation::json::{Json, Object};
use crate::translation::plan::When;
use crate::translation::shell::{quote, Value, Values};

pub type Doc = Rc<Object>;
pub type Steps = Rc<RefCell<IndexMap<String, Outcome>>>;

#[derive(Clone, Default)]
pub struct Source {
    pub repository: String,
    pub reference: String,
}

#[derive(Clone)]
pub struct Outcome {
    pub outcome: Value,
    pub conclusion: Value,
    pub outputs: Lookup,
}

#[derive(Default)]
pub struct Defaults {
    pub shell: Option<Json>,
    pub directory: Option<Json>,
}

pub struct Scope {
    pub id: String,
    pub label: String,
    pub inputs: Values,
    pub steps: Steps,
    pub env: Values,
    pub action: Value,
    pub source: Source,
    pub defaults: Defaults,
    pub depth: usize,
}

pub struct Build {
    pub contexts: Contexts,
    pub env: Values,
    pub open: Rc<Cell<bool>>,
    pub image: bool,
    pub windows: bool,
    pub body: Vec<String>,
    pub posts: Vec<String>,
    pub scripts: Vec<String>,
    pub count: usize,
    pub docker: bool,
}

#[derive(Clone)]
pub struct Group {
    pub key: String,
    pub stages: Vec<String>,
    pub outputs: Lookup,
}

pub struct Flow {
    pub source: Source,
    pub inputs: Values,
    pub prefix: String,
    pub label: String,
    pub needs: Vec<String>,
    pub when: When,
    pub groups: Vec<String>,
    pub depth: usize,
}

pub struct Target<'a> {
    pub job: &'a Doc,
    pub id: &'a str,
    pub suffix: String,
    pub label: String,
    pub contexts: Contexts,
    pub flow: &'a Flow,
    pub needs: &'a [String],
}

impl Target<'_> {
    pub fn stage(&self) -> String {
        let dash = if self.suffix.is_empty() { "" } else { "-" };

        format!("{}{}{dash}{}", self.flow.prefix, self.id, self.suffix)
    }

    pub fn groups(&self, group: &Group) -> Vec<String> {
        let mut groups = self.flow.groups.clone();

        groups.push(group.key.clone());

        groups
    }
}

pub struct Step<'a> {
    pub raw: &'a Doc,
    pub id: &'a str,
    pub title: &'a str,
    pub place: &'a str,
    pub name: String,
    pub test: String,
    pub scope: &'a Scope,
    pub contexts: Contexts,
    pub functions: Functions,
    pub env: Values,
    pub exported: Vec<String>,
    pub soft: bool,
    pub ran: Outcome,
}

impl Step<'_> {
    pub fn remember(&self, outcome: Outcome) {
        let id = self.raw.some("id").map(Json::string).unwrap_or_default();

        self.scope.steps.borrow_mut().insert(id, outcome);
    }

    pub fn wrap(&self, build: &mut Build, lines: Vec<String>) {
        build.body.push(format!("if {}; then", self.test));
        build.body.push(format!("sy_begin {}", self.name));
        build.body.extend(lines);
        build.body.push("else".into());
        build.body.push(format!("sy_skip {} {}", self.name, quote(self.id)));
        build.body.push("fi".into());
    }

    pub fn settle(&self, build: &mut Build, lines: Vec<String>) {
        let mut all = vec!["sy_rc=0".to_string()];

        all.extend(lines);
        all.push(format!("sy_end \"$sy_rc\" {} {}", quote(self.id), u8::from(self.soft)));

        self.wrap(build, all);
        self.remember(self.ran.clone());
    }

    pub fn environment(&self) -> Values {
        merged(&self.scope.env, &self.env)
    }
}

pub fn merged(first: &Values, second: &Values) -> Values {
    let mut values = first.clone();

    values.extend(second.clone());

    values
}
