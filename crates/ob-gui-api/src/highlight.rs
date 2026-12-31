use std::ops::Range;

use crate::theme::Token;

/// The colour of part of a line of source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colour {
    /// Inside the line.
    pub range: Range<usize>,
    pub token: Token,
}
