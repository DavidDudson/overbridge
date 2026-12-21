//! A fraction from 0 to 1.

use std::fmt;
use std::num::ParseFloatError;
use std::str::FromStr;

use thiserror::Error;

use crate::Count;

/// A finite fraction, 0.0 to 1.0 inclusive.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Ratio(f64);

/// Why a value is not a `Ratio`.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum RatioError {
    /// NaN, infinite, negative or above 1.
    #[error("{0} is not a fraction from 0 to 1")]
    OutOfRange(f64),
    /// The text is not a number.
    #[error("not a valid ratio: {0}")]
    NotANumber(#[from] ParseFloatError),
}

impl Ratio {
    /// `part / whole`; `None` when `whole` is zero or `part` exceeds it.
    #[must_use]
    pub fn of(part: Count, whole: Count) -> Option<Self> {
        let (part, whole) = (u64::from(part), u64::from(whole));
        if whole == 0 || part > whole {
            return None;
        }
        Some(Self(float_of(part) / float_of(whole)))
    }
}

/// The one audited integer to float step: two exact 32-bit halves, rounded once on the sum, so
/// very large counts lose low bits, which is fine for a display fraction.
pub(crate) fn float_of(count: u64) -> f64 {
    let high = u32::try_from(count >> 32).unwrap_or(u32::MAX);
    let low = u32::try_from(count & u64::from(u32::MAX)).unwrap_or(u32::MAX);
    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

impl TryFrom<f64> for Ratio {
    type Error = RatioError;

    fn try_from(raw: f64) -> Result<Self, RatioError> {
        if (0.0..=1.0).contains(&raw) {
            Ok(Self(raw))
        } else {
            Err(RatioError::OutOfRange(raw))
        }
    }
}

impl From<Ratio> for f64 {
    fn from(value: Ratio) -> Self {
        value.0
    }
}

impl FromStr for Ratio {
    type Err = RatioError;

    fn from_str(s: &str) -> Result<Self, RatioError> {
        Self::try_from(s.parse::<f64>()?)
    }
}

impl fmt::Display for Ratio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use ob_testkit::laws::{self, LawViolation};

    use super::*;

    #[test]
    fn laws() -> Result<(), LawViolation> {
        laws::fromstr_display_roundtrip::<Ratio>(&["0", "0.25", "1"])?;
        laws::fromstr_table::<Ratio>(&[
            ("1.5", false),
            ("-0.1", false),
            ("NaN", false),
            ("inf", false),
            ("x", false),
        ])?;
        laws::tryfrom_table::<Ratio, f64>(&[
            (0.0, true),
            (1.0, true),
            (1.1, false),
            (-0.0001, false),
            (f64::NAN, false),
        ])
    }

    #[test]
    fn of_divides_counts() {
        let half = Ratio::of(Count::from(1), Count::from(2)).map(f64::from);
        assert_eq!(
            half.map(|value| value.to_string()).as_deref(),
            Some("0.5"),
            "1 of 2"
        );
        assert!(
            Ratio::of(Count::from(1), Count::from(0)).is_none(),
            "zero whole"
        );
        assert!(
            Ratio::of(Count::from(3), Count::from(2)).is_none(),
            "part above whole"
        );
    }
}
