//! Whole-number quantities, one `quantity!` line each.

use std::num::ParseIntError;

use thiserror::Error;

/// A text that is not a whole number for the named quantity.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("not a valid {kind}: {source}")]
pub struct ParseQuantityError {
    kind: &'static str,
    #[source]
    source: ParseIntError,
}

impl ParseQuantityError {
    /// Wraps the integer parse failure of the named quantity.
    #[must_use]
    pub(crate) const fn new(kind: &'static str, source: ParseIntError) -> Self {
        Self { kind, source }
    }
}

/// Declares a `u64` quantity: private field, saturating `+` and `-`, checked variants, `Sum`,
/// `From<u64>`, `From<Self> for u64`, `Display` and `FromStr`. No `Deref`.
macro_rules! quantity {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
        pub struct $name(u64);

        impl $name {
            /// The zero quantity.
            pub const ZERO: Self = Self(0);

            /// `self + rhs`, or `None` on overflow.
            #[must_use]
            pub const fn checked_add(self, rhs: Self) -> Option<Self> {
                match self.0.checked_add(rhs.0) { Some(value) => Some(Self(value)), None => None }
            }

            /// `self - rhs`, or `None` when `rhs` is larger.
            #[must_use]
            pub const fn checked_sub(self, rhs: Self) -> Option<Self> {
                match self.0.checked_sub(rhs.0) { Some(value) => Some(Self(value)), None => None }
            }
        }

        impl From<u64> for $name {
            fn from(raw: u64) -> Self { Self(raw) }
        }
        impl From<$name> for u64 {
            fn from(value: $name) -> Self { value.0 }
        }
        impl core::ops::Add for $name {
            type Output = Self;
            fn add(self, rhs: Self) -> Self { Self(self.0.saturating_add(rhs.0)) }
        }
        impl core::ops::Sub for $name {
            type Output = Self;
            fn sub(self, rhs: Self) -> Self { Self(self.0.saturating_sub(rhs.0)) }
        }
        impl core::iter::Sum for $name {
            fn sum<I: Iterator<Item = Self>>(iter: I) -> Self { iter.fold(Self::ZERO, |left, right| Self(left.0.saturating_add(right.0))) }
        }
        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                core::fmt::Display::fmt(&self.0, f)
            }
        }
        impl core::str::FromStr for $name {
            type Err = ParseQuantityError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                s.parse::<u64>().map(Self).map_err(|err| ParseQuantityError::new(stringify!($name), err))
            }
        }
    };
}

quantity! {
    /// A size in bytes.
    Bytes
}
quantity! {
    /// A model token count.
    Tokens
}
quantity! {
    /// A number of items.
    Count
}
quantity! {
    /// A duration in milliseconds.
    Millis
}

#[cfg(test)]
#[expect(
    unnameable_types,
    reason = "the quantity declared here exists to test the macro expansion"
)]
mod tests {
    use ob_testkit::laws::{self, LawViolation};

    use super::*;

    quantity! {
        /// Declared here to test the expansion on a fresh type.
        Widgets
    }

    #[test]
    fn expansion_gives_saturating_ops() {
        let max = Widgets::from(u64::MAX);
        assert_eq!(u64::from(max + Widgets::from(1)), u64::MAX, "add saturates");
        assert_eq!(
            Widgets::from(3) - Widgets::from(5),
            Widgets::ZERO,
            "sub floors at zero"
        );
        assert_eq!(
            max.checked_add(Widgets::from(1)),
            None,
            "checked add overflows to None"
        );
        assert_eq!(
            Widgets::from(5).checked_sub(Widgets::from(2)),
            Some(Widgets::from(3)),
            "checked sub"
        );
        assert_eq!(
            Widgets::from(2).checked_sub(Widgets::from(5)),
            None,
            "checked sub underflows"
        );
    }

    #[test]
    fn expansion_sums_and_defaults() {
        let total: Widgets = [1_u64, 2, 3].into_iter().map(Widgets::from).sum();
        assert_eq!(total, Widgets::from(6), "sum");
        assert_eq!(Widgets::default(), Widgets::ZERO, "default is zero");
    }

    #[test]
    fn parse_error_names_the_quantity() {
        let err = "x".parse::<Bytes>().err().map(|error| error.to_string());
        assert_eq!(
            err.as_deref(),
            Some("not a valid Bytes: invalid digit found in string"),
            "error text"
        );
    }

    #[test]
    fn fromstr_laws_hold_for_every_quantity() -> Result<(), LawViolation> {
        let canonical = ["0", "1", "18446744073709551615"];
        let table = [
            ("", false),
            ("-1", false),
            ("1.5", false),
            (" 1", false),
            ("18446744073709551616", false),
        ];
        laws::fromstr_display_roundtrip::<Bytes>(&canonical)?;
        laws::fromstr_display_roundtrip::<Tokens>(&canonical)?;
        laws::fromstr_display_roundtrip::<Count>(&canonical)?;
        laws::fromstr_display_roundtrip::<Millis>(&canonical)?;
        laws::fromstr_table::<Bytes>(&table)?;
        laws::fromstr_table::<Tokens>(&table)?;
        laws::fromstr_table::<Count>(&table)?;
        laws::fromstr_table::<Millis>(&table)?;
        laws::fromstr_display_roundtrip::<Widgets>(&canonical)
    }
}
