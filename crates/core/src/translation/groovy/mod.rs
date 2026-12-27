mod expressions;
mod parser;
mod statements;
mod syntax;
mod tokens;

use crate::translation::unsupported::Result;
use parser::Parser;
use tokens::tokenize;

pub use syntax::{literal, Argument, Branch, Call, Expression, Part, Statement};

pub fn parse_groovy(source: &str) -> Result<Vec<Statement>> {
    Parser::new(tokenize(&source.replace("\r\n", "\n"), 1, 0)?).file()
}
