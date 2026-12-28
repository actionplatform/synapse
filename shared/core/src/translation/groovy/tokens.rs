use std::rc::Rc;

use super::parser::{Parser, Size, MAX_DEPTH};
use super::syntax::Part;
use crate::translation::text::is_space;
use crate::translation::unsupported::{Failure, Result};

const MAX_NAME: usize = 4096;
const MAX_SIMPLE: usize = 200;

pattern!(NAME, r"^[A-Za-z_][0-9A-Za-z_]*");
pattern!(NUMBER, r"^[0-9]+(?:\.[0-9]+)?");
pattern!(SYMBOL, r"^(?:&&|\|\||==|!=|<=|>=|\?:|\?\.|->|[-+*/%<>=!?:.,;@&|~^$\\(){}\[\]])");
pattern!(SIMPLE, r"^\$([A-Za-z_][0-9A-Za-z_]*(?:\.[A-Za-z_][0-9A-Za-z_]*)*)");

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Name,
    Number,
    Text,
    Symbol,
    End,
}

#[derive(Debug)]
pub struct Token {
    pub kind: Kind,
    pub text: String,
    pub parts: Vec<Part>,
    pub size: Size,
    pub line: usize,
    pub first: bool,
}

struct Reader<'a> {
    source: &'a str,
    position: usize,
    line: usize,
    first: bool,
    level: usize,
    tokens: Vec<Token>,
}

pub fn tokenize(source: &str, line: usize, level: usize) -> Result<Vec<Token>> {
    if level > MAX_DEPTH {
        return Err(Failure::at("the texts are nested too deep", line));
    }

    let mut reader = Reader {
        source,
        position: 0,
        line,
        first: true,
        level,
        tokens: Vec::new(),
    };

    while reader.step()? {}

    reader.first = true;
    reader.push(Kind::End, "");

    Ok(reader.tokens)
}

fn window(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);

    while !text.is_char_boundary(end) {
        end -= 1;
    }

    &text[..end]
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.position..]
    }

    fn push(&mut self, kind: Kind, text: &str) {
        self.tokens.push(Token {
            kind,
            text: text.to_string(),
            parts: Vec::new(),
            size: Size::default(),
            line: self.line,
            first: self.first,
        });
        self.first = false;
    }

    fn step(&mut self) -> Result<bool> {
        let rest = self.rest();

        let Some(letter) = rest.chars().next() else {
            return Ok(false);
        };

        if letter == '\n' {
            self.line += 1;
            self.position += 1;
            self.first = true;
        } else if is_space(letter) {
            self.position += letter.len_utf8();
        } else if rest.starts_with("//") || (rest.starts_with("#!") && self.position == 0) {
            self.position += rest.find('\n').unwrap_or(rest.len());
        } else if let Some(comment) = rest.strip_prefix("/*") {
            let Some(end) = comment.find("*/") else {
                return Err(Failure::at("a comment is not closed", self.line));
            };

            self.line += rest[..end + 2].matches('\n').count();
            self.position += end + 4;
        } else if letter == '\'' || letter == '"' {
            self.quoted(if letter == '"' { "\"" } else { "'" })?;
        } else {
            self.plain(letter)?;
        }

        Ok(true)
    }

    fn plain(&mut self, letter: char) -> Result<()> {
        let rest = self.rest();
        let start = window(rest, MAX_NAME);

        for (kind, pattern) in [(Kind::Name, &NAME), (Kind::Number, &NUMBER), (Kind::Symbol, &SYMBOL)] {
            if let Some(found) = pattern.find(start) {
                self.push(kind, found.as_str());
                self.position += found.len();

                return Ok(());
            }
        }

        let letter = if letter.len_utf16() > 1 { char::REPLACEMENT_CHARACTER } else { letter };

        Err(Failure::at(format!("\"{letter}\" is not expected"), self.line))
    }

    fn quoted(&mut self, mark: &str) -> Result<()> {
        let triple = mark.repeat(3);
        let long = self.rest().starts_with(&triple);
        let end = if long { triple.as_str() } else { mark };
        let started = self.line;
        let mut parts = Vec::new();
        let mut total = Size::default();
        let mut text = String::new();

        self.position += end.len();

        while !self.rest().starts_with(end) {
            let rest = self.rest();
            let mut letters = rest.chars();

            let letter = match letters.next() {
                Some(letter) if letter != '\n' || long => letter,
                _ => return Err(Failure::at("a text is not closed", started)),
            };

            if letter == '\\' {
                let next = letters.next();

                match next {
                    Some('\n') => self.line += 1,
                    Some(next) => text.push(escaped(next)),
                    None => {}
                }

                self.position += 1 + next.map_or(0, char::len_utf8);

                continue;
            }

            if letter == '$' && mark == "\"" {
                if let Some((inner, length)) = self.interpolation(rest)? {
                    let (value, size) = Parser::new(tokenize(inner, self.line, self.level + 1)?).whole()?;

                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }

                    parts.push(Part::Value(Rc::new(value)));
                    total.height = total.height.max(size.height);
                    total.links += size.links;
                    self.position += length;

                    continue;
                }
            }

            self.line += usize::from(letter == '\n');
            text.push(letter);
            self.position += letter.len_utf8();
        }

        if !text.is_empty() {
            parts.push(Part::Text(text));
        }

        self.position += end.len();
        self.tokens.push(Token {
            kind: Kind::Text,
            text: String::new(),
            parts,
            size: total,
            line: started,
            first: self.first,
        });
        self.first = false;

        Ok(())
    }

    fn interpolation(&self, rest: &'a str) -> Result<Option<(&'a str, usize)>> {
        if let Some(found) = SIMPLE.captures(window(rest, MAX_SIMPLE)) {
            let size = found[0].len();

            return Ok(Some((&rest[1..size], size)));
        }

        if !rest.starts_with("${") {
            return Ok(None);
        }

        let end = 2 + closing(&rest[2..], self.line)?;

        Ok(Some((&rest[2..end], end + 1)))
    }
}

fn escaped(letter: char) -> char {
    match letter {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'b' => '\u{8}',
        'f' => '\u{c}',
        other => other,
    }
}

fn closing(source: &str, line: usize) -> Result<usize> {
    let bytes = source.as_bytes();
    let mut depth = 1;
    let mut position = 0;

    while position < bytes.len() {
        match bytes[position] {
            mark @ (b'\'' | b'"') => match bytes[position + 1..].iter().position(|byte| *byte == mark) {
                Some(size) => position += size + 1,
                None => break,
            },
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }

        if depth == 0 {
            return Ok(position);
        }

        position += 1;
    }

    Err(Failure::at("a ${ in a text is not closed", line))
}
