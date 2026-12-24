//! Quantities as people write them in config: `30s`, `1h30m`, `64MiB`.
//!
//! The unit is always explicit: a bare number is an error, so a reader never has to know whether a
//! key counts seconds or milliseconds. Both types print back to the canonical text they parse from.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

use crate::{Bytes, Millis};

const DURATION_UNITS: [(&str, u64); 5] = [
    ("d", 86_400_000),
    ("h", 3_600_000),
    ("m", 60_000),
    ("s", 1_000),
    ("ms", 1),
];
const SIZE_UNITS: [(&str, u64); 4] = [
    ("GiB", 1_073_741_824),
    ("MiB", 1_048_576),
    ("KiB", 1_024),
    ("B", 1),
];

const DURATION_PATTERN: &str = "^(?:[0-9]+(?:ms|s|m|h|d))+$";
const SIZE_PATTERN: &str = "^[0-9]+(?:B|KiB|MiB|GiB)$";

/// Why a text is not a duration or a size.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HumanError {
    /// The text is empty.
    #[error("empty value. Write a number with a unit, such as {example}")]
    Empty {
        /// A valid example for the quantity.
        example: &'static str,
    },
    /// A number has no unit after it.
    #[error("`{text}` has no unit. Write one of {units}, such as {example}")]
    MissingUnit {
        /// The text as written.
        text: String,
        /// The accepted units.
        units: &'static str,
        /// A valid example for the quantity.
        example: &'static str,
    },
    /// The unit is not one of the accepted ones.
    #[error("unknown unit `{unit}` in `{text}`. Use {units}")]
    UnknownUnit {
        /// The text as written.
        text: String,
        /// The unit found.
        unit: String,
        /// The accepted units.
        units: &'static str,
    },
    /// The text is not `<number><unit>` (repeated for durations).
    #[error("`{text}` is not a number with a unit, such as {example}")]
    Malformed {
        /// The text as written.
        text: String,
        /// A valid example for the quantity.
        example: &'static str,
    },
    /// Durations list their units from largest to smallest, each once.
    #[error("`{text}` lists units out of order. Write them largest first, such as 1h30m")]
    OutOfOrder {
        /// The text as written.
        text: String,
    },
    /// The value does not fit in 64 bits.
    #[error("`{text}` is too large")]
    TooLarge {
        /// The text as written.
        text: String,
    },
}

/// How a quantity is written: its unit table, whether units may be chained, and an example.
struct Grammar {
    units: &'static [(&'static str, u64)],
    names: &'static str,
    example: &'static str,
    chained: bool,
}

const DURATION: Grammar = Grammar {
    units: &DURATION_UNITS,
    names: "ms, s, m, h, d",
    example: "30s",
    chained: true,
};
const SIZE: Grammar = Grammar {
    units: &SIZE_UNITS,
    names: "B, KiB, MiB, GiB",
    example: "64MiB",
    chained: false,
};

fn split_prefix(text: &str, keep: fn(&char) -> bool) -> (&str, &str) {
    let len = text.chars().take_while(keep).count();

    text.split_at_checked(len).unwrap_or((text, ""))
}

fn parse_units(text: &str, grammar: &Grammar) -> Result<u64, HumanError> {
    if text.is_empty() {
        return Err(HumanError::Empty {
            example: grammar.example,
        });
    }

    let malformed = || HumanError::Malformed {
        text: text.to_owned(),
        example: grammar.example,
    };
    let mut rest = text;
    let mut total: u64 = 0;
    let mut last_size = u64::MAX;

    while !rest.is_empty() {
        let (digits, after) = split_prefix(rest, char::is_ascii_digit);
        let (unit, after) = split_prefix(after, char::is_ascii_alphabetic);

        if digits.is_empty() {
            return Err(malformed());
        }

        if unit.is_empty() {
            return Err(HumanError::MissingUnit {
                text: text.to_owned(),
                units: grammar.names,
                example: grammar.example,
            });
        }

        let size = grammar
            .units
            .iter()
            .find_map(|(name, size)| (*name == unit).then_some(*size))
            .ok_or_else(|| HumanError::UnknownUnit {
                text: text.to_owned(),
                unit: unit.to_owned(),
                units: grammar.names,
            })?;
        let count: u64 = digits.parse().map_err(|_overflow| HumanError::TooLarge {
            text: text.to_owned(),
        })?;
        let part = count
            .checked_mul(size)
            .and_then(|value| total.checked_add(value))
            .ok_or_else(|| HumanError::TooLarge {
                text: text.to_owned(),
            })?;

        if size >= last_size {
            return Err(HumanError::OutOfOrder {
                text: text.to_owned(),
            });
        }

        if !grammar.chained && !after.is_empty() {
            return Err(malformed());
        }

        total = part;
        last_size = size;
        rest = after;
    }

    Ok(total)
}

fn write_chain(out: &mut fmt::Formatter<'_>, mut value: u64, grammar: &Grammar) -> fmt::Result {
    if value == 0 {
        let (unit, _) = grammar.units.last().copied().unwrap_or(("", 1));

        return write!(out, "0{unit}");
    }

    for (unit, size) in grammar.units {
        let count = value.checked_div(*size).unwrap_or(0);
        value = value.checked_rem(*size).unwrap_or(0);

        if count > 0 {
            write!(out, "{count}{unit}")?;

            if !grammar.chained {
                break;
            }
        }
    }

    Ok(())
}

/// The largest unit that divides `value` exactly, so a size prints as `64MiB`, not `67108864B`.
fn write_exact(out: &mut fmt::Formatter<'_>, value: u64, grammar: &Grammar) -> fmt::Result {
    let (unit, size) = grammar
        .units
        .iter()
        .find(|(_, size)| value != 0 && value.checked_rem(*size) == Some(0))
        .copied()
        .unwrap_or(("B", 1));

    write!(out, "{}{unit}", value.checked_div(size).unwrap_or(0))
}

/// A span of time written with units: `250ms`, `30s`, `10m`, `1h30m`, `2d`. A bare number is rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Duration(Millis);

impl Duration {
    /// The span in milliseconds.
    #[must_use]
    pub const fn millis(self) -> Millis {
        self.0
    }
}

impl From<Millis> for Duration {
    fn from(value: Millis) -> Self {
        Self(value)
    }
}

impl From<Duration> for Millis {
    fn from(value: Duration) -> Self {
        value.0
    }
}

impl FromStr for Duration {
    type Err = HumanError;

    fn from_str(text: &str) -> Result<Self, HumanError> {
        parse_units(text, &DURATION).map(|value| Self(Millis::from(value)))
    }
}

impl fmt::Display for Duration {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_chain(out, u64::from(self.0), &DURATION)
    }
}

/// A size written with units: `4000B`, `256KiB`, `64MiB`, `2GiB`. A bare number is rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ByteSize(Bytes);

impl ByteSize {
    /// The size in bytes.
    #[must_use]
    pub const fn bytes(self) -> Bytes {
        self.0
    }
}

impl From<Bytes> for ByteSize {
    fn from(value: Bytes) -> Self {
        Self(value)
    }
}

impl From<ByteSize> for Bytes {
    fn from(value: ByteSize) -> Self {
        value.0
    }
}

impl FromStr for ByteSize {
    type Err = HumanError;

    fn from_str(text: &str) -> Result<Self, HumanError> {
        parse_units(text, &SIZE).map(|value| Self(Bytes::from(value)))
    }
}

impl fmt::Display for ByteSize {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_exact(out, u64::from(self.0), &SIZE)
    }
}

macro_rules! text_serde {
    ($name:ident, $pattern:expr, $summary:expr, $example:expr) => {
        impl Serialize for $name {
            fn serialize<Out: Serializer>(&self, out: Out) -> Result<Out::Ok, Out::Error> {
                out.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<In: Deserializer<'de>>(input: In) -> Result<Self, In::Error> {
                let text = String::deserialize(input)?;

                text.parse().map_err(serde::de::Error::custom)
            }
        }

        impl JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }

            fn schema_name() -> Cow<'static, str> {
                Cow::Borrowed(stringify!($name))
            }

            fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
                json_schema!({
                    "type": "string",
                    "pattern": $pattern,
                    "description": $summary,
                    "examples": [$example],
                })
            }
        }
    };
}

text_serde!(
    Duration,
    DURATION_PATTERN,
    "A duration with units: ms, s, m, h or d, largest first (30s, 1h30m).",
    "30s"
);
text_serde!(
    ByteSize,
    SIZE_PATTERN,
    "A size with units: B, KiB, MiB or GiB (64MiB).",
    "64MiB"
);

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("250ms", 250)]
    #[case("30s", 30_000)]
    #[case("10m", 600_000)]
    #[case("1h30m", 5_400_000)]
    #[case("2d", 172_800_000)]
    #[case("1m30s500ms", 90_500)]
    #[case("0s", 0)]
    fn duration_parses_to_millis(#[case] text: &str, #[case] millis: u64) {
        let parsed: Duration = text.parse().unwrap();
        assert_eq!(u64::from(parsed.millis()), millis);
    }

    #[rstest]
    #[case("250ms")]
    #[case("30s")]
    #[case("10m")]
    #[case("1h30m")]
    #[case("2d")]
    #[case("1m30s500ms")]
    fn duration_prints_back_what_it_parsed(#[case] text: &str) {
        let parsed: Duration = text.parse().unwrap();
        assert_eq!(parsed.to_string(), text);
    }

    #[rstest]
    #[case(0, "0ms")]
    #[case(60_000, "1m")]
    #[case(90_000, "1m30s")]
    #[case(86_400_000, "1d")]
    fn duration_prints_canonically(#[case] millis: u64, #[case] text: &str) {
        assert_eq!(Duration::from(Millis::from(millis)).to_string(), text);
    }

    #[rstest]
    #[case("", "empty value. Write a number with a unit, such as 30s")]
    #[case("30", "`30` has no unit. Write one of ms, s, m, h, d, such as 30s")]
    #[case("30x", "unknown unit `x` in `30x`. Use ms, s, m, h, d")]
    #[case("s", "`s` is not a number with a unit, such as 30s")]
    #[case(
        "30s1h",
        "`30s1h` lists units out of order. Write them largest first, such as 1h30m"
    )]
    #[case(
        "1s1s",
        "`1s1s` lists units out of order. Write them largest first, such as 1h30m"
    )]
    #[case("-5s", "`-5s` is not a number with a unit, such as 30s")]
    #[case("1.5s", "`1.5s` has no unit. Write one of ms, s, m, h, d, such as 30s")]
    #[case("99999999999999999999s", "`99999999999999999999s` is too large")]
    fn duration_rejects(#[case] text: &str, #[case] why: &str) {
        let error = text.parse::<Duration>().unwrap_err();
        assert_eq!(error.to_string(), why);
    }

    #[rstest]
    #[case("4000B", 4_000)]
    #[case("256KiB", 262_144)]
    #[case("64MiB", 67_108_864)]
    #[case("2GiB", 2_147_483_648)]
    fn size_parses_and_prints_back(#[case] text: &str, #[case] bytes: u64) {
        let parsed: ByteSize = text.parse().unwrap();
        assert_eq!(u64::from(parsed.bytes()), bytes);
        assert_eq!(parsed.to_string(), text);
    }

    #[rstest]
    #[case(0, "0B")]
    #[case(1_536, "1536B")]
    #[case(4_000_000, "4000000B")]
    #[case(1_048_576, "1MiB")]
    fn size_prints_the_largest_exact_unit(#[case] bytes: u64, #[case] text: &str) {
        assert_eq!(ByteSize::from(Bytes::from(bytes)).to_string(), text);
    }

    #[rstest]
    #[case("64", "`64` has no unit. Write one of B, KiB, MiB, GiB, such as 64MiB")]
    #[case("64MB", "unknown unit `MB` in `64MB`. Use B, KiB, MiB, GiB")]
    #[case("1MiB1KiB", "`1MiB1KiB` is not a number with a unit, such as 64MiB")]
    fn size_rejects(#[case] text: &str, #[case] why: &str) {
        let error = text.parse::<ByteSize>().unwrap_err();
        assert_eq!(error.to_string(), why);
    }

    #[test]
    fn serde_round_trips_as_a_string() {
        let wrapped: (Duration, ByteSize) = serde_json::from_str(r#"["1h30m","64MiB"]"#).unwrap();
        assert_eq!(
            serde_json::to_string(&wrapped).unwrap(),
            r#"["1h30m","64MiB"]"#
        );
        assert!(
            serde_json::from_str::<Duration>("30").is_err(),
            "a bare number is no duration"
        );
    }

    #[test]
    fn schema_is_a_string_with_a_pattern() {
        let schema = schemars::schema_for!(Duration);
        let value = serde_json::to_value(&schema).unwrap();
        assert_eq!(value["type"], "string");
        assert_eq!(value["pattern"], DURATION_PATTERN);
    }
}
