use std::collections::HashMap;

use saphyr_parser::{Event, Marker, Parser, ScalarStyle, Tag};

use crate::json::{radix_number, Json, Object};
use crate::unsupported::{Failure, Result};

const MAX_DEPTH: usize = 128;
const MAX_ALIASES: usize = 100;

pattern!(INTEGER, r"^[-+]?[0-9]+$");
pattern!(OCTAL, r"^0o[0-7]+$");
pattern!(HEXADECIMAL, r"^0x[0-9a-fA-F]+$");
pattern!(FLOAT, r"^[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)(?:[eE][-+]?[0-9]+)?$");

#[derive(Default)]
struct Anchor {
    value: Json,
    weight: Weight,
    uses: usize,
    nested: usize,
}

#[derive(Clone, Default)]
struct Weight {
    leaf: bool,
    aliases: Vec<usize>,
}

enum Content {
    List(Vec<Json>),
    Map { object: Object, keys: Vec<Json>, key: Option<String> },
}

struct Frame {
    content: Content,
    anchor: usize,
    weight: Weight,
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
                let value = composer.alias(id)?;

                composer.add(value, 0, Weight { leaf: false, aliases: vec![id] }, start)?;
            }
            Event::Scalar(value, style, anchor, tag) => {
                let value = scalar(&value, style, tag.as_deref());

                composer.add(value, anchor, Weight { leaf: true, aliases: Vec::new() }, start)?;
            }
            Event::SequenceStart(anchor, _) => composer.open(Content::List(Vec::new()), anchor, start)?,
            Event::MappingStart(anchor, _) => composer.open(Content::Map { object: Object::default(), keys: Vec::new(), key: None }, anchor, start)?,
            Event::SequenceEnd | Event::MappingEnd => composer.close(start)?,
            _ => {}
        }
    }

    Ok(composer.root)
}

fn broken(message: &str, marker: &Marker) -> Failure {
    Failure::Broken { message: message.to_string(), line: Some(marker.line()), column: Some(marker.col() + 1) }
}

impl Composer {
    fn open(&mut self, content: Content, anchor: usize, start: &Marker) -> Result<()> {
        if self.frames.len() >= MAX_DEPTH {
            return Err(broken("The document is nested too deep", start));
        }

        self.frames.push(Frame { content, anchor, weight: Weight::default() });

        Ok(())
    }

    fn close(&mut self, start: &Marker) -> Result<()> {
        let frame = self.frames.pop().expect("an open collection");

        let value = match frame.content {
            Content::List(items) => Json::from(items),
            Content::Map { object, .. } => Json::from(object),
        };

        self.add(value, frame.anchor, frame.weight, start)
    }

    fn add(&mut self, value: Json, anchor: usize, weight: Weight, start: &Marker) -> Result<()> {
        if anchor > 0 {
            self.anchors.insert(anchor, Anchor { value: value.clone(), weight: weight.clone(), uses: 1, nested: 0 });
        }

        let Some(frame) = self.frames.last_mut() else {
            self.root = value;

            return Ok(());
        };

        frame.weight.leaf |= weight.leaf;

        for id in weight.aliases {
            if !frame.weight.aliases.contains(&id) {
                frame.weight.aliases.push(id);
            }
        }

        match &mut frame.content {
            Content::List(items) => items.push(value),
            Content::Map { object, key, .. } if key.is_some() => object.insert(key.take().expect("a key"), value),
            Content::Map { keys, key, object } => {
                let name = key_text(&value);

                if object.contains(&name) && keys.iter().any(|other| same_key(other, &value)) {
                    return Err(broken("Map keys must be unique", start));
                }

                keys.push(value);
                *key = Some(name);
            }
        }

        Ok(())
    }

    fn alias(&mut self, id: usize) -> Result<Json> {
        let Some(anchor) = self.anchors.get(&id) else {
            return Err(Failure::broken("This should not happen: Alias anchor was not resolved?"));
        };

        let mut nested = anchor.nested;

        if nested == 0 {
            let inner = anchor.weight.aliases.iter().filter_map(|id| self.anchors.get(id)).map(|anchor| anchor.uses * anchor.nested).max();

            nested = inner.unwrap_or(0).max(usize::from(anchor.weight.leaf));
        }

        let anchor = self.anchors.get_mut(&id).expect("a known anchor");

        anchor.uses += 1;
        anchor.nested = nested;

        if anchor.uses * nested > MAX_ALIASES {
            return Err(Failure::broken("Excessive alias count indicates a resource exhaustion attack"));
        }

        Ok(anchor.value.clone())
    }
}

fn key_text(key: &Json) -> String {
    match key {
        Json::Null => String::new(),
        Json::Array(_) | Json::Object(_) => key.stringify(0),
        other => other.coerced(),
    }
}

fn same_key(left: &Json, right: &Json) -> bool {
    match (left, right) {
        (Json::Null, Json::Null) => true,
        (Json::Bool(left), Json::Bool(right)) => left == right,
        (Json::Number(left), Json::Number(right)) => left == right,
        (Json::String(left), Json::String(right)) => left == right,
        _ => false,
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
