use std::fmt;

const DIGITS: &str = "0123456789abcdef";

/// The clusters whose ids start with the same digit. They always have the same owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Part(u8);

impl Part {
    pub const COUNT: usize = DIGITS.len();

    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT as u8).map(Self)
    }

    /// The part of a cluster, of a code that starts as one, or of any other hexadecimal text.
    pub fn of(text: &str) -> Option<Self> {
        DIGITS.find(text.chars().next()?).map(|place| Self(place as u8))
    }

    pub fn number(self) -> i32 {
        self.0.into()
    }

    pub fn numbered(number: i64) -> Option<Self> {
        Self::all().find(|part| i64::from(part.0) == number)
    }

    /// The pattern of the ids of its clusters.
    pub fn pattern(self) -> String {
        format!("{self}%")
    }
}

impl fmt::Display for Part {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_id_belongs_to_one_part() {
        for (place, digit) in DIGITS.chars().enumerate() {
            let part = Part::of(&format!("{digit}0")).unwrap();

            assert_eq!((part.number(), part.pattern()), (place as i32, format!("{digit}%")));
            assert_eq!(Part::numbered(place as i64), Some(part));
        }

        assert_eq!(Part::all().count(), Part::COUNT);
        assert_eq!(
            (Part::of(""), Part::of("G"), Part::of("A"), Part::numbered(16), Part::numbered(-1)),
            (None, None, None, None, None)
        );
    }
}
