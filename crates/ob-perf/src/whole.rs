//! Times and durations in `perf.json` and `usage.json` are doubles: the writer prints a fraction when there is one.

use num_traits::ToPrimitive as _;
use serde::de::{Deserialize as _, Deserializer, Error as _};

/// Rounds to a whole number.
pub(crate) fn whole<'de, D: Deserializer<'de>>(from: D) -> Result<i64, D::Error> {
    let value = f64::deserialize(from)?;

    value
        .round()
        .to_i64()
        .ok_or_else(|| D::Error::custom(format!("{value} is out of range")))
}

pub(crate) fn optional<'de, D: Deserializer<'de>>(from: D) -> Result<Option<i64>, D::Error> {
    Option::<f64>::deserialize(from)?
        .map(|value| {
            value
                .round()
                .to_i64()
                .ok_or_else(|| D::Error::custom(format!("{value} is out of range")))
        })
        .transpose()
}
