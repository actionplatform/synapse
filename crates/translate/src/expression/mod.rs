mod compare;
mod evaluate;
mod functions;
mod parse;
mod template;

use std::rc::Rc;

use indexmap::IndexMap;

use crate::json::Json;
use crate::shell::{Dynamic, Value, Values};
use crate::text::same_name;
use crate::unsupported::Result;

pub use evaluate::evaluate;
pub use template::{template, unwrap};

#[derive(Clone)]
pub struct Lookup(Rc<dyn Fn(&str) -> Result<Item>>);

#[derive(Clone)]
pub enum Item {
    Value(Value),
    Lookup(Lookup),
}

pub type Contexts = IndexMap<&'static str, Item>;
pub type Functions = &'static [(&'static str, fn() -> Value)];

impl Lookup {
    pub fn new(get: impl Fn(&str) -> Result<Item> + 'static) -> Self {
        Lookup(Rc::new(get))
    }

    pub fn values(values: Values) -> Self {
        Lookup::new(move |name| {
            let found = values.iter().find(|(item, _)| same_name(item, name));

            Ok(found.map_or_else(Item::null, |(_, value)| value.clone().into()))
        })
    }

    pub fn get(&self, name: &str) -> Result<Item> {
        (self.0)(name)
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
