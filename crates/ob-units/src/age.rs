use std::fmt;

use crate::Millis;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortAge(Millis);

impl From<Millis> for ShortAge {
    fn from(age: Millis) -> Self {
        Self(age)
    }
}

impl fmt::Display for ShortAge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = u64::from(self.0).saturating_add(500) / 1000;

        if seconds < 90 {
            write!(f, "{seconds}s")
        } else if seconds < 5400 {
            write!(f, "{}m", seconds.saturating_add(30) / 60)
        } else {
            write!(f, "{}h", seconds.saturating_add(1800) / 3600)
        }
    }
}
