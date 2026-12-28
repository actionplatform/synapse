use super::compare::{compare, number};
use super::functions::call;
use super::parse::{parse, Node};
use super::{condition, flag, Contexts, Functions, Item};
use crate::translation::json::Json;
use crate::translation::shell::{Dynamic, Value};
use crate::translation::text::same_name;
use crate::translation::unsupported::{refuse, Result};

const EXPRESSION_WORK: usize = 64;
const FIELD_WORK: usize = 16;

pub fn evaluate(text: &str, contexts: &Contexts, functions: Functions) -> Result<Value> {
    contexts.budget.spend(text.len() + EXPRESSION_WORK)?;

    plain(
        Scope {
            contexts,
            functions,
        }
        .run(&parse(text)?)?,
    )
}

pub fn known(item: Item, purpose: &str) -> Result<Json> {
    match item {
        Item::Value(Value::Json(value)) => Ok(value),
        _ => refuse(format!("{purpose} needs a value that is known only while the job runs")),
    }
}

fn plain(item: Item) -> Result<Value> {
    match item {
        Item::Value(value) => Ok(value),
        Item::Lookup(_) => refuse("a whole context cannot be used as a value"),
    }
}

fn filtered(node: &Node) -> bool {
    match node {
        Node::Star(_) => true,
        Node::Index(target, _) => filtered(target),
        _ => false,
    }
}

fn spread(value: &Json) -> Vec<Json> {
    match value {
        Json::Array(items) => items.to_vec(),
        Json::Object(object) => object.values().cloned().collect(),
        _ => Vec::new(),
    }
}

struct Scope<'a> {
    contexts: &'a Contexts,
    functions: Functions,
}

impl Scope<'_> {
    fn spend(&self, work: usize) -> Result<()> {
        self.contexts.budget.spend(work)
    }

    fn run(&self, node: &Node) -> Result<Item> {
        let item = self.contexts.budget.nested(|| self.item(node))?;

        if let Item::Value(value) = &item {
            self.spend(value.size())?;
        }

        Ok(item)
    }

    fn item(&self, node: &Node) -> Result<Item> {
        match node {
            Node::Value(value) => Ok(value.clone().into()),
            Node::Name(name) => self.name(name),
            Node::Index(target, key) => self.index(target, key),
            Node::Star(target) => self.star(target),
            Node::Call(name, args) => self.call(name, args),
            Node::Not(target) => self.not(target),
            Node::Binary(operator @ ("&&" | "||"), left, right) => self.logical(operator, left, right),
            Node::Binary(operator, left, right) => self.comparison(operator, left, right),
        }
    }

    fn name(&self, name: &str) -> Result<Item> {
        match self.contexts.find(name) {
            Some(item) => Ok(item.clone()),
            None => refuse(format!("\"{name}\" is not available here")),
        }
    }

    fn property(&self, target: Item, key: Item) -> Result<Item> {
        let name = known(key, "an index")?;

        let value = match target {
            Item::Lookup(lookup) => {
                self.spend(lookup.work)?;

                return lookup.get(&name.string());
            }
            Item::Value(Value::Dynamic(_)) => return refuse("a field of a value that is known only while the job runs"),
            Item::Value(Value::Json(value)) => value,
        };

        let found = match &value {
            Json::Array(items) => {
                let index = number(&name);

                (index >= 0.0 && index.fract() == 0.0).then(|| items.get(index as usize)).flatten()
            }
            Json::Object(object) => {
                let name = name.string();

                self.spend(object.iter().map(|(item, _)| item.len() + FIELD_WORK).sum())?;

                object.iter().find(|(item, _)| same_name(item, &name)).map(|(_, value)| value)
            }
            _ => None,
        };

        Ok(found.cloned().unwrap_or_default().into())
    }

    fn index(&self, target: &Node, key: &Node) -> Result<Item> {
        let (item, key) = (self.run(target)?, self.run(key)?);

        if !filtered(target) {
            return self.property(item, key);
        }

        let mut found = Vec::new();

        for item in spread(&known(item, "a filter")?) {
            let item = known(self.property(item.into(), key.clone())?, "a filter")?;

            if !matches!(item, Json::Null) {
                found.push(item);
            }
        }

        Ok(Json::from(found).into())
    }

    fn star(&self, target: &Node) -> Result<Item> {
        let items = spread(&known(self.run(target)?, "a filter")?);
        let items = if filtered(target) { items.iter().flat_map(spread).collect() } else { items };

        self.spend(items.iter().map(|item| item.size() + FIELD_WORK).sum())?;

        Ok(Json::from(items).into())
    }

    fn call(&self, name: &str, args: &[Node]) -> Result<Item> {
        let args = args.iter().map(|arg| plain(self.run(arg)?)).collect::<Result<Vec<_>>>()?;

        call(name, args, self.functions, &self.contexts.budget).map(Item::from)
    }

    fn not(&self, target: &Node) -> Result<Item> {
        Ok(match plain(self.run(target)?)? {
            Value::Dynamic(value) => flag(format!("{{ ! {}; }}", value.test)).into(),
            Value::Json(value) => (!value.truthy()).into(),
        })
    }

    fn logical(&self, operator: &str, left: &Node, right: &Node) -> Result<Item> {
        let and = operator == "&&";

        let left = match plain(self.run(left)?)? {
            Value::Json(left) if left.truthy() == and => return self.run(right),
            Value::Json(left) => return Ok(left.into()),
            Value::Dynamic(left) => left,
        };

        let right = plain(self.run(right)?)?;

        Ok(choice(operator, left, &right).into())
    }

    fn comparison(&self, operator: &str, left: &Node, right: &Node) -> Result<Item> {
        let left = plain(self.run(left)?)?;
        let right = plain(self.run(right)?)?;

        compared(operator, &left, &right).map(Item::from)
    }
}

fn choice(operator: &str, left: Dynamic, right: &Value) -> Dynamic {
    let test = format!("{{ {} {operator} {}; }}", left.test, condition(right));
    let (yes, no) = if operator == "&&" { (right.word(), left.word) } else { (left.word, right.word()) };

    Dynamic::tested(format!("\"$(if {}; then printf %s {yes}; else printf %s {no}; fi)\"", left.test), test)
}

fn compared(operator: &str, left: &Value, right: &Value) -> Result<Value> {
    let constant = match (left, right) {
        (Value::Json(left), Value::Json(right)) => return Ok(compare(operator, left, right).into()),
        (Value::Dynamic(_), constant) | (constant, _) => constant,
    };

    let comparable = matches!(constant, Value::Dynamic(_) | Value::Json(Json::String(_) | Json::Null));

    if !matches!(operator, "==" | "!=") || !comparable {
        return refuse("a comparison with a number of a value that is known only while the job runs");
    }

    let test = format!("sy_same {} {}", left.word(), right.word());

    Ok(flag(if operator == "==" { test } else { format!("{{ ! {test}; }}") }))
}
