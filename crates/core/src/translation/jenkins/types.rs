use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::translation::groovy::Call;
use crate::translation::plan::When;
use crate::translation::shell::Values;

#[derive(Clone, Default)]
pub struct Agent {
    pub labels: Vec<String>,
    pub image: String,
}

pub struct Job {
    pub name: String,
    pub label: String,
    pub agent: Agent,
    pub needs: Vec<String>,
    pub when: When,
    pub env: Rc<Values>,
    pub body: Vec<String>,
    pub scripts: Vec<String>,
    pub windows: bool,
    pub stages: usize,
}

pub struct Workspace {
    pub agent: Option<Agent>,
    pub job: Option<usize>,
    pub used: bool,
}

impl Workspace {
    pub fn new(agent: Option<Agent>) -> Self {
        Workspace {
            agent,
            job: None,
            used: false,
        }
    }
}

#[derive(Clone, Default)]
pub struct Context {
    pub env: Rc<Values>,
    pub local: Rc<RefCell<Values>>,
    pub directory: String,
    pub place: String,
}

impl Context {
    pub fn at(&self, place: impl Into<String>) -> Self {
        Context {
            place: place.into(),
            ..self.clone()
        }
    }

    pub fn with(&self, values: Values) -> Self {
        let mut local = self.local.borrow().clone();

        local.extend(values);

        Context {
            local: Rc::new(RefCell::new(local)),
            ..self.clone()
        }
    }
}

pub type Sections = HashMap<String, Rc<Call>>;

pub struct Stage {
    pub name: String,
    pub title: String,
    pub sections: Sections,
}
