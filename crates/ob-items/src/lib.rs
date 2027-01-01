//! Lists the items of files of a registered language by syntax alone, and how a diff changed them.
//! Pure: the caller reads the files. Not for the hook: it links the grammars.

mod changes;
mod fan;
mod parse;

use std::ops::RangeInclusive;

use ob_units::Bytes;

pub use changes::{Change, Edit, FileItems, FileText, Located, Status, changes};
pub use ob_syntax::Kind;

/// A side over this size yields no items.
#[must_use]
pub fn default_limit() -> Bytes {
    Bytes::from(512 * 1024)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub name: String,
    /// Enclosing modules, impls and classes joined by `::`; empty at the top level.
    pub container: String,
    /// 1-based, from the first attribute or decorator to the closing line.
    pub lines: RangeInclusive<usize>,
    /// The line that names the item.
    pub header: usize,
    /// The line its body opens on; absent for an item without one.
    pub body: Option<usize>,
}

/// The innermost item holding the 1-based `line`.
#[must_use]
pub fn enclosing(items: &[Item], line: usize) -> Option<&Item> {
    items
        .iter()
        .rev()
        .filter(|item| item.lines.contains(&line))
        .min_by_key(|item| item.lines.end().saturating_sub(*item.lines.start()))
}
