//! Law checks for parsing types, run from each crate's own tests with literal tables.
//!
//! Every helper returns `Result<(), LawViolation>` so a test is `fn t() -> Result<(), LawViolation>`
//! and calls the law with `?`: no `unwrap`, and the failure names the type and the input.

use std::any::type_name;
use std::fmt::{Debug, Display};
use std::str::FromStr;

use thiserror::Error;

/// A law that did not hold, with the type and input that broke it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LawViolation {
    /// `FromStr` rejected an input the table says is canonical.
    #[error("{ty}: '{input}' should parse but failed: {error}")]
    Rejected {
        /// The type under test.
        ty: &'static str,
        /// The input text.
        input: Box<str>,
        /// The error `FromStr` or `TryFrom` returned.
        error: Box<str>,
    },
    /// An input the table says is invalid was accepted.
    #[error("{ty}: {input} should be rejected but was accepted")]
    Accepted {
        /// The type under test.
        ty: &'static str,
        /// The input, as `Debug` text.
        input: Box<str>,
    },
    /// `Display` of the parsed value is not the input text.
    #[error("{ty}: '{input}' displays as '{shown}'")]
    DisplayMismatch {
        /// The type under test.
        ty: &'static str,
        /// The input text.
        input: Box<str>,
        /// What `Display` printed.
        shown: Box<str>,
    },
    /// Parsing what `Display` printed gave a different value.
    #[error("{ty}: '{input}' does not survive parse, display, parse")]
    NotStable {
        /// The type under test.
        ty: &'static str,
        /// The input text.
        input: Box<str>,
    },
}

/// Every canonical input parses, displays as itself and parses back to an equal value.
///
/// # Errors
///
/// Returns the first [`LawViolation`]: an input that is rejected, displays differently, or parses back to an unequal value.
pub fn fromstr_display_roundtrip<T>(canonical: &[&str]) -> Result<(), LawViolation>
where
    T: FromStr + Display + PartialEq,
    T::Err: Display,
{
    let ty = type_name::<T>();
    for input in canonical {
        let value = input.parse::<T>().map_err(|err| LawViolation::Rejected {
            ty,
            input: (*input).into(),
            error: err.to_string().into(),
        })?;
        let shown = value.to_string();
        if shown != *input {
            return Err(LawViolation::DisplayMismatch {
                ty,
                input: (*input).into(),
                shown: shown.into(),
            });
        }
        if shown.parse::<T>().ok().as_ref() != Some(&value) {
            return Err(LawViolation::NotStable {
                ty,
                input: (*input).into(),
            });
        }
    }
    Ok(())
}

/// Each `(text, accepted)` row parses (or fails to) as the table says.
///
/// # Errors
///
/// Returns the first [`LawViolation`] for a row whose outcome differs from its `accepted` flag.
pub fn fromstr_table<T>(rows: &[(&str, bool)]) -> Result<(), LawViolation>
where
    T: FromStr,
    T::Err: Display,
{
    let ty = type_name::<T>();
    for (input, accepted) in rows {
        match (input.parse::<T>(), accepted) {
            (Ok(_), true) | (Err(_), false) => {}
            (Ok(_), false) => {
                return Err(LawViolation::Accepted {
                    ty,
                    input: format!("{input:?}").into(),
                });
            }
            (Err(err), true) => {
                return Err(LawViolation::Rejected {
                    ty,
                    input: (*input).into(),
                    error: err.to_string().into(),
                });
            }
        }
    }
    Ok(())
}

/// Each `(raw, accepted)` row converts (or fails to) as the table says.
///
/// # Errors
///
/// Returns the first [`LawViolation`] for a row whose outcome differs from its `accepted` flag.
pub fn tryfrom_table<T, R>(rows: &[(R, bool)]) -> Result<(), LawViolation>
where
    T: TryFrom<R>,
    T::Error: Display,
    R: Clone + Debug,
{
    let ty = type_name::<T>();
    for (raw, accepted) in rows {
        match (T::try_from(raw.clone()), accepted) {
            (Ok(_), true) | (Err(_), false) => {}
            (Ok(_), false) => {
                return Err(LawViolation::Accepted {
                    ty,
                    input: format!("{raw:?}").into(),
                });
            }
            (Err(err), true) => {
                return Err(LawViolation::Rejected {
                    ty,
                    input: format!("{raw:?}").into(),
                    error: err.to_string().into(),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct Even(u8);

    impl FromStr for Even {
        type Err = String;
        fn from_str(s: &str) -> Result<Self, String> {
            let number: u8 = s
                .parse()
                .map_err(|err| format!("'{s}' is not a number: {err}"))?;
            if number.is_multiple_of(2) {
                Ok(Self(number))
            } else {
                Err(format!("{number} is odd"))
            }
        }
    }

    impl Display for Even {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{}", self.0)
        }
    }

    #[derive(Debug, PartialEq)]
    struct Padded(u8);

    impl FromStr for Padded {
        type Err = String;
        fn from_str(s: &str) -> Result<Self, String> {
            s.trim()
                .parse()
                .map(Self)
                .map_err(|err| format!("no: {err}"))
        }
    }

    impl Display for Padded {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{:03}", self.0)
        }
    }

    impl TryFrom<u8> for Even {
        type Error = String;
        fn try_from(byte: u8) -> Result<Self, String> {
            byte.to_string().parse()
        }
    }

    #[test]
    fn roundtrip_passes_for_a_faithful_type() {
        assert_eq!(
            fromstr_display_roundtrip::<Even>(&["0", "12"]),
            Ok(()),
            "faithful type"
        );
    }

    #[test]
    fn roundtrip_names_the_display_mismatch() {
        let err = fromstr_display_roundtrip::<Padded>(&["7"])
            .err()
            .map(|error| error.to_string());
        assert_eq!(
            err.as_deref(),
            Some("ob_testkit::laws::tests::Padded: '7' displays as '007'"),
            "mismatch message"
        );
    }

    #[test]
    fn roundtrip_names_a_rejected_input() {
        let err = fromstr_display_roundtrip::<Even>(&["3"])
            .err()
            .map(|error| error.to_string());
        assert_eq!(
            err.as_deref(),
            Some("ob_testkit::laws::tests::Even: '3' should parse but failed: 3 is odd"),
            "rejection message"
        );
    }

    #[test]
    fn fromstr_table_flags_both_directions() {
        assert_eq!(
            fromstr_table::<Even>(&[("2", true), ("3", false), ("x", false)]),
            Ok(()),
            "ok table"
        );
        let accepted = fromstr_table::<Even>(&[("4", false)])
            .err()
            .map(|err| err.to_string());
        assert_eq!(
            accepted.as_deref(),
            Some("ob_testkit::laws::tests::Even: \"4\" should be rejected but was accepted"),
            "accepted message"
        );
        assert!(
            fromstr_table::<Even>(&[("5", true)]).is_err(),
            "odd must be flagged as rejected"
        );
    }

    #[test]
    fn tryfrom_table_flags_both_directions() {
        assert_eq!(
            tryfrom_table::<Even, u8>(&[(2, true), (3, false)]),
            Ok(()),
            "ok table"
        );
        assert!(
            tryfrom_table::<Even, u8>(&[(3, true)]).is_err(),
            "odd must be flagged"
        );
        assert!(
            tryfrom_table::<Even, u8>(&[(2, false)]).is_err(),
            "even must be flagged"
        );
    }
}
