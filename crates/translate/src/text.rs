use std::cmp::Ordering;

macro_rules! space {
    () => {
        r"[[\s--\x{85}]\x{feff}]"
    };
}

macro_rules! pattern {
    ($name:ident, $($part:expr),+) => {
        static $name: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new(concat!($($part),+)).expect("a valid pattern"));
    };
}

pub fn is_space(letter: char) -> bool {
    (letter.is_whitespace() && letter != '\u{85}') || letter == '\u{feff}'
}

pub fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

pub fn is_word(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == '_'
}

pub fn prefix(text: &str, units: usize) -> String {
    if text.len() <= units {
        return text.to_string();
    }

    String::from_utf16_lossy(&text.encode_utf16().take(units).collect::<Vec<_>>())
}

pub fn same_name(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

pub fn code_units(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}
