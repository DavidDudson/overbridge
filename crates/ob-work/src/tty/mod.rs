//! Terminal plumbing shared by the interactive panes (`artifacts viewer`, `local-review-pane`).

use std::time::Duration;

pub(crate) mod input;
pub(crate) mod raw;
pub(crate) mod style;
#[cfg(test)]
pub(crate) mod tests;

/// What a pane needs of its terminal: tests drive a pane with a scripted one.
pub(crate) trait Terminal {
    /// Columns and rows, 80 by 24 when the terminal will not say.
    fn size(&self) -> (usize, usize);
    /// The bytes waiting within `wait`: empty on a timeout, `None` once input is closed.
    fn read(&mut self, wait: Duration) -> Option<Vec<u8>>;
    fn write(&mut self, frame: &str);
}
