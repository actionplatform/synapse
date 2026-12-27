use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;

/// A column or a parameter of a statement, in a form every database takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value<'a> {
    Null,
    Text(&'a str),
    Number(i64),
    Flag(bool),
    Time(SystemTime),
    Bytes(&'a [u8]),
}

pub trait Row {
    fn get(&self, index: usize) -> Value<'_>;
}

pub fn micros(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_micros()).unwrap_or(i64::MAX))
}

impl Value<'_> {
    pub fn present(self) -> Option<Self> {
        (self != Self::Null).then_some(self)
    }

    pub fn text(self) -> String {
        match self {
            Self::Text(text) => text.to_string(),
            other => panic!("{other:?} is not a text"),
        }
    }

    pub fn number(self) -> u64 {
        match self {
            Self::Number(number) => number as u64,
            other => panic!("{other:?} is not a number"),
        }
    }

    pub fn flag(self) -> bool {
        match self {
            Self::Flag(flag) => flag,
            Self::Number(number) => number != 0,
            other => panic!("{other:?} is not a flag"),
        }
    }

    pub fn time(self) -> SystemTime {
        match self {
            Self::Time(time) => time,
            Self::Number(micros) => UNIX_EPOCH + Duration::from_micros(micros.max(0) as u64),
            other => panic!("{other:?} is not a time"),
        }
    }

    pub fn bytes(self) -> Bytes {
        match self {
            Self::Bytes(bytes) => Bytes::copy_from_slice(bytes),
            other => panic!("{other:?} is not binary"),
        }
    }
}

impl<'a> From<&'a str> for Value<'a> {
    fn from(text: &'a str) -> Self {
        Self::Text(text)
    }
}

impl<'a> From<&'a String> for Value<'a> {
    fn from(text: &'a String) -> Self {
        Self::Text(text)
    }
}

impl<'a> From<&'a Bytes> for Value<'a> {
    fn from(bytes: &'a Bytes) -> Self {
        Self::Bytes(bytes)
    }
}

impl From<u64> for Value<'_> {
    fn from(number: u64) -> Self {
        Self::Number(i64::try_from(number).unwrap_or(i64::MAX))
    }
}

impl From<u32> for Value<'_> {
    fn from(number: u32) -> Self {
        Self::Number(number.into())
    }
}

impl From<bool> for Value<'_> {
    fn from(flag: bool) -> Self {
        Self::Flag(flag)
    }
}

impl From<SystemTime> for Value<'_> {
    fn from(time: SystemTime) -> Self {
        Self::Time(time)
    }
}

impl<'a, T: Into<Value<'a>>> From<Option<T>> for Value<'a> {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}
