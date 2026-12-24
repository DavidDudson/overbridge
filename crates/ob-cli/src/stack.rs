//! gh-stack catalogs, read through `ob-stacks`.

use std::path::Path;

pub use ob_stacks::{Cover, Stack, containing, cover};

/// Every stack in the catalogs of bare repo `bare`, a stack listed twice once. None for a catalog
/// or folder that cannot be read, or a shape gh-stack does not write.
#[must_use]
pub fn read_stacks(bare: &Path) -> Option<Vec<Stack>> {
    ob_stacks::stacks_at(bare).ok()
}
