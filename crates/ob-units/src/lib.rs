//! Quantities as types. A function that takes bytes takes `Bytes`, not `u64`; one that takes a
//! duration in milliseconds takes `Millis`. This is the only crate where raw integer and float
//! arithmetic is allowed: every operator here saturates or returns `Option`, so callers never
//! overflow or divide by zero.
//!
//! Fields are private and there is no `Deref`. Lossless conversions are `From`, fallible ones
//! are `TryFrom` or `FromStr` with a specific error.

mod human;
mod percent;
mod quantity;
mod ratio;

pub use human::{ByteSize, Duration, HumanError};
pub use percent::{Percent, PercentError};
pub use quantity::{Bytes, Count, Millis, ParseQuantityError, Tokens};
pub use ratio::{Ratio, RatioError};
