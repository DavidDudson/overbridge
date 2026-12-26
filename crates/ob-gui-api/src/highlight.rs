//! The port a toolkit-free pane colours source text through.

use std::fmt::Debug;
use std::ops::Range;

use crate::theme::Token;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colour {
    /// Inside the line.
    pub range: Range<usize>,
    pub token: Token,
}

pub trait Highlight: Debug {
    /// The colours of each of `lines`, read as one text in `path`'s language; empty for a language it does not know.
    fn highlight(&self, path: &str, lines: &[&str]) -> Vec<Vec<Colour>>;
}
