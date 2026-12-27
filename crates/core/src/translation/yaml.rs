use std::collections::{HashMap, HashSet};
use std::mem::{discriminant, Discriminant};

use indexmap::IndexSet;
use saphyr_parser::{Event, Marker, Parser, ScalarStyle, Tag};

use crate::translation::json::{radix_number, Json, Object};
use crate::translation::unsupported::{Failure, Result};

const MAX_DEPTH: usize = 128;
const MAX_ALIASES: usize = 100;
const MAX_KEY: usize = 1024;
const TOO_DEEP: &str = "The document is nested too deep";

pattern!(INTEGER, r"^[-+]?[0-9]+$");
pattern!(OCTAL, r"^0o[0-7]+$");
pattern!(HEXADECIMAL, r"^0x[0-9a-fA-F]+$");
pattern!(FLOAT, r"^[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)(?:[eE][-+]?[0-9]+)?$");

#[derive(Default)]
struct Anchor {
    value: Json,
    shape: Shape,
    uses: usize,
    nested: usize,
}

#[derive(Clone, Default)]
struct Shape {
    depth: usize,
    aliases: IndexSet<usize>,
}

enum Content {
    List(Vec<Json>),
    Map { object: Object, keys: HashSet<(Discriminant<Json>, String)>, key: Option<String> },
}

struct Frame {
    content: Content,
    anchor: usize,
    shape: Shape,
}

#[derive(Default)]
struct Composer {
    frames: Vec<Frame>,
    anchors: HashMap<usize, Anchor>,
    root: Json,
}

pub fn parse(text: &str) -> Result<Json> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut composer = Composer::default();
    let mut documents = 0;

    for event in Parser::new_from_str(text) {
        let (event, span) = event.map_err(|failure| broken(failure.info(), failure.marker()))?;
        let start = &span.start;

        match event {
            Event::DocumentStart(_) => {
                documents += 1;

                if documents > 1 {
                    return Err(broken("Source contains multiple documents; please use YAML.parseAllDocuments()", start));
                }
            }
            Event::Alias(id) => {
                let (value, depth) = composer.alias(id)?;

                if composer.frames.len() + depth > MAX_DEPTH {
                    return Err(broken(TOO_DEEP, start));
                }

                composer.add(
                    value,
                    0,
                    Shape {
                        depth,
                        aliases: IndexSet::from([id]),
                    },
                    start,
                )?;
            }
            Event::Scalar(value, style, anchor, tag) => {
                let value = scalar(&value, style, tag.as_deref());

                composer.add(value, anchor, Shape::default(), start)?;
            }
            Event::SequenceStart(anchor, _) => composer.open(Content::List(Vec::new()), anchor, start)?,
            Event::MappingStart(anchor, _) => composer.open(
                Content::Map {
                    object: Object::default(),
                    keys: HashSet::new(),
                    key: None,
                },
                anchor,
                start,
            )?,
            Event::SequenceEnd | Event::MappingEnd => composer.close(start)?,
            _ => {}
        }
    }

    Ok(composer.root)
}

fn broken(message: &str, marker: &Marker) -> Failure {
    Failure::Broken {
        message: message.to_string(),
        line: Some(marker.line()),
        column: Some(marker.col() + 1),
    }
}

impl Composer {
    fn open(&mut self, content: Content, anchor: usize, start: &Marker) -> Result<()> {
        if self.frames.len() >= MAX_DEPTH {
            return Err(broken(TOO_DEEP, start));
        }

        self.frames.push(Frame {
            content,
            anchor,
            shape: Shape::default(),
        });

        Ok(())
    }

    fn close(&mut self, start: &Marker) -> Result<()> {
        let mut frame = self.frames.pop().expect("an open collection");

        frame.shape.depth += 1;

        let value = match frame.content {
            Content::List(items) => Json::from(items),
            Content::Map { object, .. } => Json::from(object),
        };

        self.add(value, frame.anchor, frame.shape, start)
    }

    fn add(&mut self, value: Json, anchor: usize, shape: Shape, start: &Marker) -> Result<()> {
        if anchor > 0 {
            self.anchors.insert(
                anchor,
                Anchor {
                    value: value.clone(),
                    shape: shape.clone(),
                    uses: 1,
                    nested: 0,
                },
            );
        }

        let Some(frame) = self.frames.last_mut() else {
            self.root = value;

            return Ok(());
        };

        frame.shape.depth = frame.shape.depth.max(shape.depth);
        frame.shape.aliases.extend(shape.aliases);

        match &mut frame.content {
            Content::List(items) => items.push(value),
            Content::Map { object, key, .. } if key.is_some() => object.insert(key.take().expect("a key"), value),
            Content::Map { keys, key, .. } => {
                let Some(name) = key_text(&value) else {
                    return Err(broken("A key is too long", start));
                };

                if is_unique_key(&value) && !keys.insert((discriminant(&value), name.clone())) {
                    return Err(broken("Map keys must be unique", start));
                }

                *key = Some(name);
            }
        }

        Ok(())
    }

    fn alias(&mut self, id: usize) -> Result<(Json, usize)> {
        let Some(anchor) = self.anchors.get(&id) else {
            return Err(Failure::broken("This should not happen: Alias anchor was not resolved?"));
        };

        let mut nested = anchor.nested;

        if nested == 0 {
            let inner =
                anchor.shape.aliases.iter().filter_map(|id| self.anchors.get(id)).map(|anchor| anchor.uses * anchor.nested).max();

            nested = inner.unwrap_or(0).max(1);
        }

        let anchor = self.anchors.get_mut(&id).expect("a known anchor");

        anchor.uses += 1;
        anchor.nested = nested;

        if anchor.uses * nested > MAX_ALIASES {
            return Err(Failure::broken("Excessive alias count indicates a resource exhaustion attack"));
        }

        Ok((anchor.value.clone(), anchor.shape.depth))
    }
}

fn key_text(key: &Json) -> Option<String> {
    match key {
        Json::Null => Some(String::new()),
        Json::Array(_) | Json::Object(_) => key.stringify_within(0, MAX_KEY),
        other => Some(other.coerced()),
    }
}

fn is_unique_key(key: &Json) -> bool {
    match key {
        Json::Number(number) => !number.is_nan(),
        key => key.is_primitive(),
    }
}

fn scalar(text: &str, style: ScalarStyle, tag: Option<&Tag>) -> Json {
    let Some(tag) = tag else {
        return if style == ScalarStyle::Plain { resolve(text) } else { Json::from(text) };
    };

    let whole = INTEGER.is_match(text) || OCTAL.is_match(text) || HEXADECIMAL.is_match(text);

    match (tag.suffix.as_str(), resolve(text)) {
        _ if !tag.is_yaml_core_schema() => Json::from(text),
        ("null", Json::Null) => Json::Null,
        ("bool", Json::Bool(value)) => Json::Bool(value),
        ("int", Json::Number(number)) if whole => Json::Number(number),
        ("float", Json::Number(number)) if !whole => Json::Number(number),
        _ => Json::from(text),
    }
}

fn resolve(text: &str) -> Json {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Json::Null,
        "true" | "True" | "TRUE" => return Json::Bool(true),
        "false" | "False" | "FALSE" => return Json::Bool(false),
        ".nan" | ".NaN" | ".NAN" => return Json::Number(f64::NAN),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => return Json::Number(f64::INFINITY),
        "-.inf" | "-.Inf" | "-.INF" => return Json::Number(f64::NEG_INFINITY),
        _ => {}
    }

    if OCTAL.is_match(text) {
        return Json::Number(radix_number(&text[2..], 8));
    }

    if HEXADECIMAL.is_match(text) {
        return Json::Number(radix_number(&text[2..], 16));
    }

    if INTEGER.is_match(text) || FLOAT.is_match(text) {
        return text.parse().map_or_else(|_| Json::from(text), Json::Number);
    }

    Json::from(text)
}
