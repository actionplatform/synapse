use std::rc::Rc;

use super::syntax::{Call, Expression, Statement};
use super::tokens::{Kind, Token};
use crate::translation::unsupported::{Failure, Result};

pub const MAX_DEPTH: usize = 50;

const MAX_HEIGHT: usize = 60;
const MAX_LINKS: usize = 500;

#[derive(Clone, Copy, Debug, Default)]
pub struct Size {
    pub height: usize,
    pub links: usize,
}

pub struct Parser {
    pub tokens: Vec<Token>,
    pub position: usize,
    pub depth: usize,
    pub blocks: usize,
    pub size: Size,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Parser {
            tokens,
            position: 0,
            depth: 0,
            blocks: 0,
            size: Size::default(),
        }
    }

    pub fn token(&self) -> &Token {
        &self.tokens[self.position]
    }

    pub fn is(&self, symbol: &str) -> bool {
        self.is_at(symbol, 0)
    }

    pub fn is_at(&self, symbol: &str, offset: usize) -> bool {
        self.tokens.get(self.position + offset).is_some_and(|token| token.kind == Kind::Symbol && token.text == symbol)
    }

    pub fn accept(&mut self, symbol: &str) -> bool {
        let found = self.is(symbol);

        self.position += usize::from(found);

        found
    }

    pub fn expect(&mut self, symbol: &str) -> Result<()> {
        if self.accept(symbol) {
            Ok(())
        } else {
            self.fail(format!("expected \"{symbol}\""))
        }
    }

    pub fn fail<T>(&self, message: impl Into<String>) -> Result<T> {
        Err(Failure::at(message, self.token().line))
    }

    pub fn unexpected<T>(&self) -> Result<T> {
        let Token { kind, text, .. } = self.token();

        self.fail(if *kind == Kind::End { "the file ends too early".to_string() } else { format!("\"{text}\" is not expected") })
    }

    pub fn raise(&mut self, height: usize) -> Result<()> {
        self.size.height = height;

        if height > MAX_HEIGHT {
            return self.fail("an expression is nested too deep");
        }

        Ok(())
    }

    pub fn link(&mut self, links: usize) -> Result<()> {
        self.size.links += links;

        if self.size.links > MAX_LINKS {
            return self.fail("an expression is too long");
        }

        Ok(())
    }

    pub fn whole(mut self) -> Result<(Expression, Size)> {
        let value = self.expression()?;

        if self.token().kind != Kind::End {
            return self.unexpected();
        }

        Ok((value, self.size))
    }

    pub fn file(mut self) -> Result<Vec<Statement>> {
        let mut found: Vec<Statement> = Vec::new();

        while self.token().kind != Kind::End {
            let line = self.token().line;

            if self.accept(";") {
                continue;
            }

            match self.statement() {
                Ok(statement) => found.push(statement),
                Err(failure) => {
                    if !found.iter().filter_map(Statement::call).any(|call| call.name == "pipeline") {
                        return Err(failure);
                    }

                    let broken = Some(failure.message().to_string());

                    found.push(Statement::Call(Rc::new(Call {
                        broken,
                        line,
                        ..Call::default()
                    })));

                    break;
                }
            }
        }

        Ok(found)
    }
}
