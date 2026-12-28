use crate::translation::json::{parse_number, Json};
use crate::translation::text::trim;
use crate::translation::unsupported::{refuse, Result};

const MAX_TOKENS: usize = 1000;
const MAX_DEPTH: usize = 50;

pattern!(
    TOKEN,
    "^",
    space!(),
    r"*(?:('(?:[^']|'')*')|(-?0[xX][0-9a-fA-F]+|-?[0-9]+(?:\.[0-9]+)?(?:[eE][-+]?[0-9]+)?)|([A-Za-z_][0-9A-Za-z_-]*)|(&&|\|\||==|!=|<=|>=|[<>!()\[\].,*]))"
);

const OPERATORS: [&[&str]; 4] = [&["||"], &["&&"], &["==", "!="], &["<=", ">=", "<", ">"]];

pub enum Node {
    Value(Json),
    Name(String),
    Index(Box<Node>, Box<Node>),
    Star(Box<Node>),
    Call(String, Vec<Node>),
    Not(Box<Node>),
    Binary(&'static str, Box<Node>, Box<Node>),
}

#[derive(PartialEq)]
enum Token<'a> {
    Text(&'a str),
    Number(&'a str),
    Name(&'a str),
    Symbol(&'a str),
}

struct Parser<'a> {
    text: &'a str,
    tokens: Vec<Token<'a>>,
    position: usize,
    depth: usize,
}

pub fn parse(text: &str) -> Result<Node> {
    let tokens = tokenize(text)?;
    let mut parser = Parser {
        text: trim(text),
        tokens,
        position: 0,
        depth: 0,
    };
    let tree = parser.expression()?;

    if parser.position < parser.tokens.len() {
        return parser.unreadable();
    }

    Ok(tree)
}

fn tokenize(text: &str) -> Result<Vec<Token<'_>>> {
    let mut tokens = Vec::new();
    let mut rest = trim(text);

    while !rest.is_empty() {
        let Some(found) = TOKEN.captures(rest) else {
            return refuse(format!("cannot read the expression \"{}\" at \"{}\"", trim(text), trim(rest)));
        };

        let part = |index: usize| found.get(index).map(|part| part.as_str());

        let token = part(1)
            .map(Token::Text)
            .or_else(|| part(2).map(Token::Number))
            .or_else(|| part(3).map(Token::Name))
            .or_else(|| part(4).map(Token::Symbol));

        tokens.push(token.expect("one kind of token"));
        rest = &rest[found[0].len()..];

        if tokens.len() > MAX_TOKENS {
            return refuse("an expression is too long");
        }
    }

    Ok(tokens)
}

impl<'a> Parser<'a> {
    fn unreadable<T>(&self) -> Result<T> {
        refuse(format!("cannot read the expression \"{}\"", self.text))
    }

    fn peek(&self, symbol: &str) -> bool {
        matches!(self.tokens.get(self.position), Some(Token::Symbol(found)) if *found == symbol)
    }

    fn accept(&mut self, symbol: &str) -> bool {
        let found = self.peek(symbol);

        self.position += usize::from(found);

        found
    }

    fn expect(&mut self, symbol: &str) -> Result<()> {
        if self.accept(symbol) {
            return Ok(());
        }

        refuse(format!("the expression \"{}\" lacks \"{symbol}\"", self.text))
    }

    fn deeper(&mut self, next: fn(&mut Self) -> Result<Node>) -> Result<Node> {
        self.depth += 1;

        if self.depth > MAX_DEPTH {
            return refuse("an expression is nested too deep");
        }

        let node = next(self)?;

        self.depth -= 1;

        Ok(node)
    }

    fn expression(&mut self) -> Result<Node> {
        self.deeper(|parser| parser.binary(0))
    }

    fn binary(&mut self, level: usize) -> Result<Node> {
        let Some(operators) = OPERATORS.get(level) else {
            return self.unary();
        };

        let mut left = self.binary(level + 1)?;

        while let Some(operator) = operators.iter().find(|operator| self.accept(operator)) {
            left = Node::Binary(operator, Box::new(left), Box::new(self.binary(level + 1)?));
        }

        Ok(left)
    }

    fn unary(&mut self) -> Result<Node> {
        if self.accept("!") {
            return Ok(Node::Not(Box::new(self.deeper(Self::unary)?)));
        }

        self.postfix()
    }

    fn postfix(&mut self) -> Result<Node> {
        let mut target = self.primary()?;

        loop {
            let dot = self.accept(".");

            if !dot && !self.accept("[") {
                return Ok(target);
            }

            if self.accept("*") {
                target = Node::Star(Box::new(target));
            } else if dot {
                target = Node::Index(Box::new(target), Box::new(Node::Value(self.field()?.into())));
            } else {
                target = Node::Index(Box::new(target), Box::new(self.expression()?));
            }

            if !dot {
                self.expect("]")?;
            }
        }
    }

    fn field(&mut self) -> Result<&'a str> {
        let Some(Token::Name(name)) = self.tokens.get(self.position) else {
            return self.unreadable();
        };

        self.position += 1;

        Ok(name)
    }

    fn primary(&mut self) -> Result<Node> {
        if self.accept("(") {
            let inner = self.expression()?;

            self.expect(")")?;

            return Ok(inner);
        }

        let name = match self.tokens.get(self.position) {
            None | Some(Token::Symbol(_)) => return self.unreadable(),
            Some(Token::Text(text)) => {
                self.position += 1;

                return Ok(Node::Value(text[1..text.len() - 1].replace("''", "'").into()));
            }
            Some(Token::Number(text)) => {
                self.position += 1;

                return Ok(Node::Value(Json::Number(parse_number(text))));
            }
            Some(Token::Name(name)) => *name,
        };

        self.position += 1;

        let lower = name.to_lowercase();

        match lower.as_str() {
            "true" => return Ok(Node::Value(Json::Bool(true))),
            "false" => return Ok(Node::Value(Json::Bool(false))),
            "null" => return Ok(Node::Value(Json::Null)),
            _ => {}
        }

        if !self.accept("(") {
            return Ok(Node::Name(name.to_string()));
        }

        let mut args = Vec::new();

        while !self.accept(")") {
            args.push(self.expression()?);

            if !self.peek(")") {
                self.expect(",")?;
            }
        }

        Ok(Node::Call(lower, args))
    }
}
