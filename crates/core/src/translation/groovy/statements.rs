use std::rc::Rc;

use super::parser::{Parser, MAX_DEPTH};
use super::syntax::{Argument, Branch, Call, Statement};
use super::tokens::{Kind, Token};
use crate::translation::unsupported::{Failure, Result};

const LAZY: [&str; 4] = ["script", "expression", "triggers", "libraries"];
const WORDS: [&str; 9] = ["try", "for", "while", "switch", "throw", "new", "import", "class", "assert"];
const OPERATORS: [&str; 12] = ["==", "!=", "&&", "||", "?", "?:", "+", "<", ">", "<=", ">=", "?."];
const AFTER_CALL: [&str; 7] = [".", "==", "!=", "&&", "||", "?", "+"];

pub fn is_scripted(word: &str) -> bool {
    WORDS.contains(&word)
}

impl Parser {
    fn statements(&mut self) -> Result<Vec<Statement>> {
        let mut found = Vec::new();

        while !self.is("}") {
            if self.token().kind == Kind::End {
                return self.unexpected();
            }

            if !self.accept(";") {
                found.push(self.statement()?);
            }
        }

        Ok(found)
    }

    fn block(&mut self) -> Result<Vec<Statement>> {
        self.expect("{")?;

        let found = self.statements()?;

        self.expect("}")?;

        Ok(found)
    }

    fn body(&mut self) -> Result<Vec<Statement>> {
        if self.is("{") {
            self.block()
        } else {
            Ok(vec![self.statement()?])
        }
    }

    fn lazy(&mut self) -> Result<(Option<Vec<Statement>>, Option<String>)> {
        let (start, depth, blocks) = (self.position, self.depth, self.blocks);

        let failure = match self.block() {
            Ok(block) => return Ok((Some(block), None)),
            Err(failure) => failure,
        };

        (self.position, self.depth, self.blocks) = (start, depth, blocks);

        let mut open = 0;

        loop {
            if self.is("{") {
                open += 1;
            } else if self.is("}") {
                open -= 1;
            }

            if self.token().kind == Kind::End {
                return Err(failure);
            }

            self.position += 1;

            if open == 0 {
                let line = match &failure {
                    Failure::Broken { line, .. } => line.unwrap_or_default(),
                    Failure::Unsupported(_) => 0,
                };

                return Ok((None, Some(format!("line {line}: {}", failure.message()))));
            }
        }
    }

    pub fn statement(&mut self) -> Result<Statement> {
        self.blocks += 1;

        if self.blocks > MAX_DEPTH {
            return self.fail("the blocks are nested too deep");
        }

        let statement = self.read_statement()?;

        self.blocks -= 1;

        Ok(statement)
    }

    fn read_statement(&mut self) -> Result<Statement> {
        let Token { line, kind, .. } = *self.token();

        if self.is("@") {
            return self.fail("shared libraries are not supported");
        }

        if matches!(kind, Kind::Text | Kind::Number) || self.is("!") || self.is("(") {
            return self.nameless(line);
        }

        if kind != Kind::Name {
            return self.unexpected();
        }

        let text = self.token().text.clone();

        if is_scripted(&text) {
            return self.fail(format!("\"{text}\" is scripted code, which is not supported"));
        }

        if text == "return" {
            self.position += 1;

            let args = if self.is("}") || self.token().first { Vec::new() } else { vec![self.unnamed()?] };

            return Ok(call(Call {
                name: text,
                args,
                line,
                ..Call::default()
            }));
        }

        if text == "if" && self.is_at("(", 1) {
            return self.choice(line);
        }

        let next = &self.tokens[self.position + 1];

        if next.kind == Kind::Name && !next.first && (self.is_at("=", 2) || (text == "def" && !self.is_at("(", 2))) {
            self.position += 1;

            if !self.is_at("=", 1) {
                return self.fail("a variable has no value");
            }
        }

        self.command(line)
    }

    fn unnamed(&mut self) -> Result<Argument> {
        Ok(Argument {
            name: None,
            value: Rc::new(self.expression()?),
        })
    }

    fn nameless(&mut self, line: usize) -> Result<Statement> {
        let args = vec![self.unnamed()?];

        Ok(call(Call {
            args,
            line,
            ..Call::default()
        }))
    }

    fn choice(&mut self, line: usize) -> Result<Statement> {
        self.position += 2;

        let test = Rc::new(self.expression()?);

        self.expect(")")?;

        let yes = self.body()?;
        let other = self.token().kind == Kind::Name && self.token().text == "else";

        self.position += usize::from(other);

        let no = if other { self.body()? } else { Vec::new() };

        Ok(Statement::If {
            branch: Rc::new(Branch { test, yes, no }),
            line,
        })
    }

    fn follows(&self, symbols: &[&str]) -> bool {
        let token = self.token();

        token.kind == Kind::Symbol && !token.first && symbols.contains(&token.text.as_str())
    }

    fn command(&mut self, line: usize) -> Result<Statement> {
        let start = self.position;
        let mut name = self.token().text.clone();
        let mut single = true;

        self.position += 1;

        while self.is(".") && self.tokens[self.position + 1].kind == Kind::Name {
            name.push('.');
            name.push_str(&self.tokens[self.position + 1].text);
            single = false;
            self.position += 2;
        }

        if self.accept("=") {
            return Ok(Statement::Assign {
                name,
                value: Rc::new(self.expression()?),
                line,
            });
        }

        if self.follows(&OPERATORS) || (!single && self.follows(&["["])) {
            self.position = start;

            return self.nameless(line);
        }

        let mut args = Vec::new();

        if self.is("(") && !self.token().first {
            self.position += 1;
            args = self.arguments(")")?;

            if self.follows(&AFTER_CALL) {
                self.position = start;

                return self.nameless(line);
            }
        } else if !self.token().first && !self.is("{") && !self.is("}") && !self.is(";") {
            args.push(self.argument()?);

            while self.accept(",") {
                args.push(self.argument()?);
            }
        }

        let (block, broken) = if !self.is("{") {
            (None, None)
        } else if LAZY.contains(&name.as_str()) {
            self.lazy()?
        } else {
            (Some(self.block()?), None)
        };

        Ok(call(Call {
            name,
            args,
            block,
            broken,
            line,
        }))
    }
}

fn call(call: Call) -> Statement {
    Statement::Call(Rc::new(call))
}
