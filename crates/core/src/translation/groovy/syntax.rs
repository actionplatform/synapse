use std::rc::Rc;

use crate::translation::json::{number_text, Json};
use crate::translation::unsupported::{refuse, Result};

#[derive(Debug)]
pub enum Part {
    Text(String),
    Value(Rc<Expression>),
}

#[derive(Debug)]
pub enum Expression {
    Text(Vec<Part>),
    Constant(Json),
    Name(String),
    Member(Rc<Expression>, String),
    Call(Rc<Expression>, Vec<Argument>),
    List(Vec<Argument>),
    Not(Rc<Expression>),
    Binary(&'static str, Rc<Expression>, Rc<Expression>),
    Choice { test: Rc<Expression>, yes: Rc<Expression>, no: Rc<Expression> },
}

#[derive(Clone, Debug)]
pub struct Argument {
    pub name: Option<String>,
    pub value: Rc<Expression>,
}

#[derive(Debug, Default)]
pub struct Call {
    pub name: String,
    pub args: Vec<Argument>,
    pub block: Option<Vec<Statement>>,
    pub broken: Option<String>,
    pub line: usize,
}

#[derive(Debug)]
pub struct Branch {
    pub test: Rc<Expression>,
    pub yes: Vec<Statement>,
    pub no: Vec<Statement>,
}

#[derive(Clone, Debug)]
pub enum Statement {
    Call(Rc<Call>),
    Assign { name: String, value: Rc<Expression>, line: usize },
    If { branch: Rc<Branch>, line: usize },
}

impl Statement {
    pub fn line(&self) -> usize {
        match self {
            Statement::Call(call) => call.line,
            Statement::Assign { line, .. } | Statement::If { line, .. } => *line,
        }
    }

    pub fn call(&self) -> Option<&Rc<Call>> {
        match self {
            Statement::Call(call) => Some(call),
            _ => None,
        }
    }
}

impl Call {
    pub fn statements(&self) -> &[Statement] {
        self.block.as_deref().unwrap_or_default()
    }

    pub fn first(&self) -> Option<&Rc<Expression>> {
        self.args.first().map(|item| &item.value)
    }
}

pub fn literal(value: Option<&Rc<Expression>>) -> Result<String> {
    match value.map(Rc::as_ref) {
        None => Ok(String::new()),
        Some(Expression::Constant(Json::Number(number))) => Ok(number_text(*number)),
        Some(Expression::Constant(value)) => Ok(value.string()),
        Some(Expression::Name(name)) => Ok(name.clone()),
        Some(Expression::Text(parts)) => parts.iter().map(fixed).collect(),
        Some(_) => refuse("a fixed text is needed here"),
    }
}

fn fixed(part: &Part) -> Result<&str> {
    match part {
        Part::Text(text) => Ok(text),
        Part::Value(_) => refuse("a fixed text is needed here"),
    }
}
