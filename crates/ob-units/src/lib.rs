//! Quantities as types: bytes are `Bytes` and milliseconds `Millis`, not `u64`.
//!
//! The only crate allowed raw integer and float arithmetic: every operator saturates or returns `Option`, so callers
//! never overflow or divide by zero. Fields are private and there is no `Deref`; lossless conversions are `From`,
//! fallible ones `TryFrom` or `FromStr` with a specific error.

mod age;
mod figures;
mod human;
mod percent;
mod quantity;
mod ratio;

pub use age::ShortAge;
pub use figures::{count_text, nearest, share_text, span_text, tenths};
pub use human::{ByteSize, Duration, HumanError};
pub use percent::{Percent, PercentError};
pub use quantity::{Bytes, Count, Millis, ParseQuantityError, Tokens};
pub use ratio::{Ratio, RatioError};
