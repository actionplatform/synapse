use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::translation::text::trim;

pattern!(DECIMAL, r"^[-+]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][-+]?[0-9]+)?$");

const VALUE_WEIGHT: usize = 8;

#[derive(Clone, Debug, Default)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Rc<Vec<Json>>),
    Object(Rc<Object>),
}

#[derive(Clone, Debug, Default)]
pub struct Object {
    numbers: BTreeMap<u32, (String, Json)>,
    names: IndexMap<String, Json>,
}

impl Object {
    pub fn insert(&mut self, name: impl Into<String>, value: Json) {
        let name = name.into();

        if let Some(number) = index(&name) {
            self.numbers.insert(number, (name, value));
        } else {
            self.names.insert(name, value);
        }
    }

    pub fn get(&self, name: &str) -> Option<&Json> {
        match index(name) {
            Some(number) => self.numbers.get(&number).map(|(_, value)| value),
            None => self.names.get(name),
        }
    }

    pub fn some(&self, name: &str) -> Option<&Json> {
        self.get(name).filter(|value| !matches!(value, Json::Null))
    }

    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Json)> {
        self.numbers.values().map(|(name, value)| (name, value)).chain(&self.names)
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.iter().map(|(name, _)| name)
    }

    pub fn values(&self) -> impl Iterator<Item = &Json> {
        self.iter().map(|(_, value)| value)
    }

    pub fn weight(&self) -> usize {
        self.iter().map(|(name, value)| name.len() + value.weight()).sum()
    }

    pub fn len(&self) -> usize {
        self.numbers.len() + self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<K: Into<String>> FromIterator<(K, Json)> for Object {
    fn from_iter<I: IntoIterator<Item = (K, Json)>>(items: I) -> Self {
        let mut object = Object::default();

        for (name, value) in items {
            object.insert(name, value);
        }

        object
    }
}

fn index(name: &str) -> Option<u32> {
    let number = name.parse::<u32>().ok()?;

    (number != u32::MAX && number.to_string() == name).then_some(number)
}

impl From<&str> for Json {
    fn from(text: &str) -> Self {
        Json::String(text.to_string())
    }
}

impl From<String> for Json {
    fn from(text: String) -> Self {
        Json::String(text)
    }
}

impl From<bool> for Json {
    fn from(value: bool) -> Self {
        Json::Bool(value)
    }
}

impl From<Vec<Json>> for Json {
    fn from(items: Vec<Json>) -> Self {
        Json::Array(Rc::new(items))
    }
}

impl From<Object> for Json {
    fn from(object: Object) -> Self {
        Json::Object(Rc::new(object))
    }
}

impl Json {
    pub fn truthy(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(value) => *value,
            Json::Number(number) => *number != 0.0 && !number.is_nan(),
            Json::String(text) => !text.is_empty(),
            Json::Array(_) | Json::Object(_) => true,
        }
    }

    pub fn string(&self) -> String {
        match self {
            Json::Null => String::new(),
            Json::Array(_) => "Array".to_string(),
            Json::Object(_) => "Object".to_string(),
            other => other.coerced(),
        }
    }

    pub fn coerced(&self) -> String {
        match self {
            Json::Null => "null".to_string(),
            Json::Bool(value) => value.to_string(),
            Json::Number(number) => number_text(*number),
            Json::String(text) => text.clone(),
            Json::Object(_) => "[object Object]".to_string(),
            Json::Array(items) => {
                let items: Vec<String> =
                    items.iter().map(|item| if matches!(item, Json::Null) { String::new() } else { item.coerced() }).collect();

                items.join(",")
            }
        }
    }

    pub fn number(&self) -> f64 {
        match self {
            Json::Null => 0.0,
            Json::Bool(value) => f64::from(u8::from(*value)),
            Json::Number(number) => *number,
            other => parse_number(&other.coerced()),
        }
    }

    pub fn is_primitive(&self) -> bool {
        !matches!(self, Json::Array(_) | Json::Object(_))
    }

    pub fn stringify(&self, indent: usize) -> String {
        self.stringify_within(indent, usize::MAX).unwrap_or_default()
    }

    pub fn stringify_within(&self, indent: usize, limit: usize) -> Option<String> {
        let mut out = String::new();

        write(self, Layout { indent, limit }, 0, &mut out);

        (out.len() <= limit).then_some(out)
    }

    pub fn size(&self) -> usize {
        match self {
            Json::String(text) => text.len(),
            _ => 0,
        }
    }

    pub fn weight(&self) -> usize {
        let inner: usize = match self {
            Json::Array(items) => items.iter().map(Json::weight).sum(),
            Json::Object(object) => object.weight(),
            value => value.size(),
        };

        inner + VALUE_WEIGHT
    }

    pub fn parse(text: &str) -> Option<Json> {
        serde_json::from_str(text).ok()
    }
}

pub fn number_text(number: f64) -> String {
    if number.is_nan() {
        return "NaN".to_string();
    }

    if number == 0.0 {
        return "0".to_string();
    }

    let sign = if number < 0.0 { "-" } else { "" };

    if number.is_infinite() {
        return format!("{sign}Infinity");
    }

    let scientific = format!("{:e}", number.abs());
    let (mantissa, exponent) = scientific.split_once('e').expect("an exponent");
    let digits = mantissa.replace('.', "");
    let point = exponent.parse::<i32>().expect("a number") + 1;
    let count = digits.len() as i32;

    if (count..=21).contains(&point) {
        return format!("{sign}{digits}{}", "0".repeat((point - count) as usize));
    }

    if (1..=21).contains(&point) {
        let (whole, part) = digits.split_at(point as usize);

        return format!("{sign}{whole}.{part}");
    }

    if (-5..=0).contains(&point) {
        return format!("{sign}0.{}{digits}", "0".repeat(-point as usize));
    }

    let power = point - 1;
    let direction = if power < 0 { "-" } else { "+" };
    let (first, rest) = digits.split_at(1);
    let dot = if rest.is_empty() { "" } else { "." };

    format!("{sign}{first}{dot}{rest}e{direction}{}", power.abs())
}

pub fn radix_number(digits: &str, radix: u32) -> f64 {
    if digits.is_empty() {
        return f64::NAN;
    }

    digits
        .chars()
        .try_fold(0.0, |total, digit| Some(total * f64::from(radix) + f64::from(digit.to_digit(radix)?)))
        .unwrap_or(f64::NAN)
}

pub fn parse_number(text: &str) -> f64 {
    let text = trim(text);

    match text {
        "" => return 0.0,
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }

    for (marks, radix) in [(["0x", "0X"], 16), (["0o", "0O"], 8), (["0b", "0B"], 2)] {
        if let Some(digits) = marks.iter().find_map(|mark| text.strip_prefix(mark)) {
            return radix_number(digits, radix);
        }
    }

    if DECIMAL.is_match(text) {
        text.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

#[derive(Clone, Copy)]
struct Layout {
    indent: usize,
    limit: usize,
}

fn write(value: &Json, layout: Layout, depth: usize, out: &mut String) {
    match value {
        Json::Number(number) if !number.is_finite() => out.push_str("null"),
        Json::String(text) => write_text(text, out),
        Json::Array(items) => write_list(items.iter().map(|item| (None, item)), ['[', ']'], layout, depth, out),
        Json::Object(object) => write_list(object.iter().map(|(name, item)| (Some(name), item)), ['{', '}'], layout, depth, out),
        other => out.push_str(&other.coerced()),
    }
}

fn write_list<'a>(
    items: impl Iterator<Item = (Option<&'a String>, &'a Json)>,
    [open, close]: [char; 2],
    layout: Layout,
    depth: usize,
    out: &mut String,
) {
    let Layout { indent, limit } = layout;

    let line = |depth: usize, out: &mut String| {
        if indent > 0 {
            out.push('\n');
            out.push_str(&" ".repeat(indent * depth));
        }
    };

    let mut empty = true;

    out.push(open);

    for (name, item) in items {
        if out.len() > limit {
            return;
        }

        if !empty {
            out.push(',');
        }

        empty = false;
        line(depth + 1, out);

        if let Some(name) = name {
            write_text(name, out);
            out.push_str(if indent > 0 { ": " } else { ":" });
        }

        write(item, layout, depth + 1, out);
    }

    if !empty {
        line(depth, out);
    }

    out.push(close);
}

fn write_text(text: &str, out: &mut String) {
    out.push('"');

    for letter in text.chars() {
        match letter {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            letter if letter < ' ' => out.push_str(&format!("\\u{:04x}", letter as u32)),
            letter => out.push(letter),
        }
    }

    out.push('"');
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        out.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Json, E> {
        Ok(Json::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Json, E> {
        Ok(Json::Number(value as f64))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Json, E> {
        Ok(Json::Number(value as f64))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Json, E> {
        Ok(Json::Number(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<Json, E> {
        Ok(Json::from(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Json, A::Error> {
        let mut list = Vec::new();

        while let Some(item) = items.next_element()? {
            list.push(item);
        }

        Ok(Json::from(list))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut items: A) -> Result<Json, A::Error> {
        let mut object = Object::default();

        while let Some((name, item)) = items.next_entry::<String, Json>()? {
            object.insert(name, item);
        }

        Ok(Json::from(object))
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(JsonVisitor)
    }
}
