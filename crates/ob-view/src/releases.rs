//! The releases view, from the file obd's watch tick writes.

use ob_proto::gui::{Release, Releases};
use serde::Deserialize;

/// `<meta>/releases.json`. A file never read is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Input {
    /// Epoch ms of the last read that worked, 0 before one has.
    pub at: u64,
    pub releases: Vec<Release>,
}

#[must_use]
pub fn releases(input: Input) -> Releases {
    Releases {
        read_at: (input.at > 0).then_some(input.at),
        releases: input.releases,
    }
}
