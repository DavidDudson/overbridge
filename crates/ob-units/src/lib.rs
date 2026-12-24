//! Quantities as types.
//!
//! The only crate allowed raw arithmetic: every operator saturates or returns `Option`. Fields are private and there is no
//! `Deref`; lossless conversions are `From`, fallible ones `TryFrom` or `FromStr` with a specific error.

mod human;
mod percent;
mod quantity;
mod ratio;

pub use human::{ByteSize, Duration, HumanError};
pub use percent::{Percent, PercentError};
pub use quantity::{Bytes, Count, Millis, ParseQuantityError, Tokens};
pub use ratio::{Ratio, RatioError};
