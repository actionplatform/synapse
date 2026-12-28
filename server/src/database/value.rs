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
    fn find(&self, column: &str) -> Result<Value<'_>, String>;
}

impl dyn Row + '_ {
    pub fn read<T: Column>(&self, column: &str) -> Result<T, String> {
        let value = self.find(column)?;

        T::from_value(value).ok_or_else(|| format!("the column {column} holds {}", value.kind()))
    }
}

pub trait Column: Sized {
    fn from_value(value: Value<'_>) -> Option<Self>;
}

pub fn micros(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| i64::try_from(since.as_micros()).unwrap_or(i64::MAX))
}

impl Value<'_> {
    pub fn size(self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Bytes(bytes) => bytes.len(),
            Self::Null | Self::Number(_) | Self::Flag(_) | Self::Time(_) => 0,
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Self::Null => "nothing",
            Self::Text(_) => "a text",
            Self::Number(_) => "a number",
            Self::Flag(_) => "a flag",
            Self::Time(_) => "a time",
            Self::Bytes(_) => "binary data",
        }
    }
}

impl Column for String {
    fn from_value(value: Value<'_>) -> Option<Self> {
        match value {
            Value::Text(text) => Some(text.to_string()),
            _ => None,
        }
    }
}

impl Column for u64 {
    fn from_value(value: Value<'_>) -> Option<Self> {
        match value {
            Value::Number(number) => number.try_into().ok(),
            _ => None,
        }
    }
}

impl Column for u32 {
    fn from_value(value: Value<'_>) -> Option<Self> {
        u64::from_value(value)?.try_into().ok()
    }
}

impl Column for bool {
    fn from_value(value: Value<'_>) -> Option<Self> {
        match value {
            Value::Flag(flag) => Some(flag),
            Value::Number(number) => Some(number != 0),
            _ => None,
        }
    }
}

impl Column for SystemTime {
    fn from_value(value: Value<'_>) -> Option<Self> {
        match value {
            Value::Time(time) => Some(time),
            Value::Number(micros) => Some(UNIX_EPOCH + Duration::from_micros(micros.max(0) as u64)),
            _ => None,
        }
    }
}

impl Column for Bytes {
    fn from_value(value: Value<'_>) -> Option<Self> {
        match value {
            Value::Bytes(bytes) => Some(Bytes::copy_from_slice(bytes)),
            _ => None,
        }
    }
}

impl<T: Column> Column for Option<T> {
    fn from_value(value: Value<'_>) -> Option<Self> {
        match value {
            Value::Null => Some(None),
            value => T::from_value(value).map(Some),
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
