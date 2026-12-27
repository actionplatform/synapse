mod compare;
mod evaluate;
mod functions;
mod parse;
mod template;

use std::rc::Rc;

use indexmap::IndexMap;

use crate::translation::budget::Budget;
use crate::translation::json::Json;
use crate::translation::shell::{size_of, Dynamic, Value, Values};
use crate::translation::text::same_name;
use crate::translation::unsupported::Result;

pub use evaluate::evaluate;
pub use template::{template, unwrap};

type Find = dyn Fn(&str) -> Result<Item>;

#[derive(Clone)]
pub struct Lookup {
    read: Rc<Find>,
    work: usize,
}

#[derive(Clone)]
pub enum Item {
    Value(Value),
    Lookup(Lookup),
}

pub type Functions = &'static [(&'static str, fn() -> Value)];

#[derive(Clone)]
pub struct Contexts {
    items: IndexMap<&'static str, Item>,
    pub budget: Budget,
}

impl Contexts {
    pub fn new(budget: &Budget) -> Self {
        Contexts {
            items: IndexMap::new(),
            budget: budget.clone(),
        }
    }

    pub fn insert(&mut self, name: &'static str, item: Item) {
        self.items.insert(name, item);
    }

    pub fn get(&self, name: &str) -> Option<&Item> {
        self.items.get(name)
    }

    pub fn find(&self, name: &str) -> Option<&Item> {
        self.items.iter().find(|(item, _)| same_name(item, name)).map(|(_, item)| item)
    }
}

impl Lookup {
    pub fn new(get: impl Fn(&str) -> Result<Item> + 'static) -> Self {
        Lookup {
            read: Rc::new(get),
            work: 0,
        }
    }

    pub fn values(values: Values) -> Self {
        let work = size_of(&values);

        let lookup = Lookup::new(move |name| {
            let found = values.iter().find(|(item, _)| same_name(item, name));

            Ok(found.map_or_else(Item::null, |(_, value)| value.clone().into()))
        });

        Lookup { work, ..lookup }
    }

    pub fn get(&self, name: &str) -> Result<Item> {
        (self.read)(name)
    }
}

impl Item {
    pub fn null() -> Self {
        Item::Value(Value::Json(Json::Null))
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Item::Value(value) if value.is_null())
    }
}

impl<T: Into<Value>> From<T> for Item {
    fn from(value: T) -> Self {
        Item::Value(value.into())
    }
}

impl From<Lookup> for Item {
    fn from(lookup: Lookup) -> Self {
        Item::Lookup(lookup)
    }
}

pub fn condition(value: &Value) -> String {
    match value {
        Value::Dynamic(value) => value.test.clone(),
        Value::Json(value) => value.truthy().to_string(),
    }
}

pub fn flag(test: impl Into<String>) -> Value {
    let test = test.into();

    Dynamic::tested(format!("\"$(if {test}; then echo true; else echo false; fi)\""), test).into()
}
