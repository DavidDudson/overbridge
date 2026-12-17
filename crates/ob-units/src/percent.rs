//! A whole percentage from 0 to 100.

use std::fmt;
use std::num::ParseIntError;
use std::str::FromStr;

use thiserror::Error;

use crate::Count;

/// A whole number of percent, 0 to 100 inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Percent(u8);

/// Why a value is not a `Percent`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PercentError {
    /// The value is above 100.
    #[error("{0} is above 100 percent")]
    Above(u8),
    /// The text is not a whole number from 0 to 255.
    #[error("not a valid percent: {0}")]
    NotANumber(#[from] ParseIntError),
}

impl Percent {
    /// `part` of `whole`, rounded down; `None` when `whole` is zero or `part` exceeds it.
    #[must_use]
    pub fn of(part: Count, whole: Count) -> Option<Self> {
        let (part, whole) = (u128::from(u64::from(part)), u128::from(u64::from(whole)));
        if whole == 0 || part > whole {
            return None;
        }
        part.saturating_mul(100)
            .checked_div(whole)
            .and_then(|pct| u8::try_from(pct).ok())
            .map(Self)
    }
}

impl TryFrom<u8> for Percent {
    type Error = PercentError;

    fn try_from(raw: u8) -> Result<Self, PercentError> {
        if raw > 100 {
            Err(PercentError::Above(raw))
        } else {
            Ok(Self(raw))
        }
    }
}

impl From<Percent> for u8 {
    fn from(value: Percent) -> Self {
        value.0
    }
}

impl FromStr for Percent {
    type Err = PercentError;

    fn from_str(s: &str) -> Result<Self, PercentError> {
        Self::try_from(s.parse::<u8>()?)
    }
}

impl fmt::Display for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use ob_testkit::laws::{self, LawViolation};
    use rstest::rstest;

    use super::*;

    #[test]
    fn laws() -> Result<(), LawViolation> {
        laws::fromstr_display_roundtrip::<Percent>(&["0", "7", "100"])?;
        laws::fromstr_table::<Percent>(&[
            ("101", false),
            ("256", false),
            ("-1", false),
            ("", false),
            ("5%", false),
        ])?;
        laws::tryfrom_table::<Percent, u8>(&[(0, true), (100, true), (101, false), (255, false)])
    }

    #[rstest]
    #[case(1, 3, Some(33))]
    #[case(2, 3, Some(66))]
    #[case(0, 5, Some(0))]
    #[case(5, 5, Some(100))]
    #[case(1, 0, None)]
    #[case(6, 5, None)]
    #[case(u64::MAX, u64::MAX, Some(100))]
    fn of_rounds_down(#[case] part: u64, #[case] whole: u64, #[case] want: Option<u8>) {
        let got = Percent::of(Count::from(part), Count::from(whole)).map(u8::from);
        assert_eq!(got, want, "{part} of {whole}");
    }

    #[test]
    fn errors_name_the_problem() {
        let above = Percent::try_from(150).err().map(|err| err.to_string());
        assert_eq!(above.as_deref(), Some("150 is above 100 percent"), "above");
    }
}
