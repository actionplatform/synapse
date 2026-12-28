use std::rc::Rc;

use super::parser::{Parser, MAX_DEPTH};
use super::statements::is_scripted;
use super::syntax::{Argument, Expression, Part};
use super::tokens::Kind;
use crate::translation::json::{parse_number, Json};
use crate::translation::unsupported::Result;

const LEVELS: [&[&str]; 5] = [&["||"], &["&&"], &["==", "!=", "<", ">", "<=", ">="], &["+", "-"], &["*", "/", "%"]];

impl Parser {
    pub fn arguments(&mut self, end: &str) -> Result<Vec<Argument>> {
        let mut found = Vec::new();
        let mut height = 0;

        self.size.height = 0;

        if self.is(":") && self.is_at(end, 1) {
            self.position += 2;

            return Ok(found);
        }

        while !self.accept(end) {
            found.push(self.argument()?);
            height = height.max(self.size.height);

            if !self.is(end) {
                self.expect(",")?;
            }
        }

        self.size.height = height;

        Ok(found)
    }

    pub fn argument(&mut self) -> Result<Argument> {
        let name = self.argument_name();

        Ok(Argument {
            name,
            value: Rc::new(self.expression()?),
        })
    }

    fn argument_name(&mut self) -> Option<String> {
        let token = self.token();

        if (matches!(token.kind, Kind::Name | Kind::Text) || self.is("$")) && self.is_at(":", 1) {
            let name = match (token.kind, token.parts.first()) {
                (Kind::Text, None) => String::new(),
                (Kind::Text, Some(Part::Text(text))) => text.clone(),
                (Kind::Text, Some(Part::Value(_))) => "[object Object]".to_string(),
                _ => token.text.clone(),
            };

            self.position += 2;

            return Some(name);
        }

        if self.is("$") && self.is_at(":", 2) {
            let name = format!("${}", self.tokens[self.position + 1].text);

            self.position += 3;

            return Some(name);
        }

        None
    }

    pub fn expression(&mut self) -> Result<Expression> {
        if self.depth == 0 {
            self.size.links = 0;
        }

        self.depth += 1;

        if self.depth > MAX_DEPTH {
            return self.fail("an expression is nested too deep");
        }

        let value = self.choice_expression()?;

        self.depth -= 1;

        Ok(value)
    }

    fn choice_expression(&mut self) -> Result<Expression> {
        let test = self.binary(0)?;
        let height = self.size.height;

        if self.accept("?:") {
            let test = Rc::new(test);
            let no = Rc::new(self.expression()?);

            self.raise(height.max(self.size.height) + 1)?;

            return Ok(Expression::Choice {
                yes: Rc::clone(&test),
                test,
                no,
            });
        }

        if !self.accept("?") {
            return Ok(test);
        }

        let yes = Rc::new(self.expression()?);
        let height = height.max(self.size.height);

        self.expect(":")?;

        let no = Rc::new(self.expression()?);

        self.raise(height.max(self.size.height) + 1)?;

        Ok(Expression::Choice {
            test: Rc::new(test),
            yes,
            no,
        })
    }

    fn binary(&mut self, level: usize) -> Result<Expression> {
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };

        let mut left = self.binary(level + 1)?;
        let mut height = self.size.height;
        let mut single = true;

        while let Some(operator) = operators.iter().find(|item| self.accept(item)) {
            self.link(1)?;

            left = Expression::Binary(operator, Rc::new(left), Rc::new(self.binary(level + 1)?));
            height = height.max(self.size.height);
            single = false;
        }

        self.raise(height + usize::from(!single))?;

        Ok(left)
    }

    fn unary(&mut self) -> Result<Expression> {
        let mut count = 0;

        while self.accept("!") {
            count += 1;
        }

        let value = self.postfix()?;

        self.raise(self.size.height + count)?;

        Ok((0..count).fold(value, |value, _| Expression::Not(Rc::new(value))))
    }

    fn postfix(&mut self) -> Result<Expression> {
        let mut target = self.primary()?;

        loop {
            let height = self.size.height;

            if self.is(".") || self.is("?.") {
                self.position += 1;

                if self.token().kind != Kind::Name {
                    return self.unexpected();
                }

                target = Expression::Member(Rc::new(target), self.token().text.clone());
                self.position += 1;
                self.size.height = 0;
            } else if self.is("(") && !self.token().first {
                self.position += 1;
                target = Expression::Call(Rc::new(target), self.arguments(")")?);
            } else if matches!(target, Expression::Name(_)) && self.token().kind == Kind::Text && !self.token().first {
                let value = Rc::new(self.expression()?);

                target = Expression::Call(Rc::new(target), vec![Argument { name: None, value }]);
            } else {
                return Ok(target);
            }

            self.raise(height.max(self.size.height) + 1)?;
        }
    }

    fn primary(&mut self) -> Result<Expression> {
        if self.accept("(") {
            let inner = self.expression()?;

            self.expect(")")?;

            return Ok(inner);
        }

        if self.accept("[") {
            let items = self.arguments("]")?;

            self.raise(self.size.height + 1)?;

            return Ok(Expression::List(items));
        }

        let kind = self.token().kind;

        if matches!(kind, Kind::Symbol | Kind::End) {
            return self.unexpected();
        }

        let text = self.token().text.clone();

        if kind == Kind::Name && is_scripted(&text) {
            return self.fail(format!("\"{text}\" is scripted code, which is not supported"));
        }

        if kind == Kind::Text {
            let size = self.token().size;

            self.link(size.links)?;
            self.raise(size.height + 1)?;

            return Ok(self.text());
        }

        self.position += 1;
        self.size.height = 1;

        Ok(match (kind, text.as_str()) {
            (Kind::Number, _) => Expression::Constant(Json::Number(parse_number(&text))),
            (_, "true") => Expression::Constant(true.into()),
            (_, "false") => Expression::Constant(false.into()),
            (_, "null") => Expression::Constant(Json::Null),
            _ => Expression::Name(text),
        })
    }

    fn text(&mut self) -> Expression {
        let parts = &self.token().parts;

        let parts = parts
            .iter()
            .map(|part| match part {
                Part::Text(text) => Part::Text(text.clone()),
                Part::Value(value) => Part::Value(Rc::clone(value)),
            })
            .collect();

        self.position += 1;

        Expression::Text(parts)
    }
}
