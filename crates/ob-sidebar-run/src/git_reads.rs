//! The catalog and git reads behind the listing's stack layers and the card and finish facts.

use std::path::Path;

use ob_stacks::{Stack, StackError, containing, local_stacks};

/// The branches of the multi-layer stack holding `branch`; empty when none.
///
/// An unreadable catalog reads as empty, so the workspace is not taken to hold a branch it may
/// not hold.
#[must_use]
pub fn layers_of(catalog: Result<Vec<Stack>, StackError>, branch: &str) -> Vec<String> {
    catalog.map_or_else(
        |_| Vec::new(),
        |stacks| {
            let layers = containing(&stacks, branch).map_or(&[][..], |found| &*found.layers);

            if layers.len() > 1 {
                layers.iter().map(|layer| layer.branch.clone()).collect()
            } else {
                Vec::new()
            }
        },
    )
}

/// The layers of `branch`'s stack in `repo`, from the catalogs under `root`.
#[must_use]
pub fn stack_layers(root: &Path, repo: &str, branch: &str) -> Vec<String> {
    layers_of(local_stacks(root, repo), branch)
}

/// HEAD commit time in epoch ms, from git's answer.
#[must_use]
pub fn head_time(read: impl Fn(&Path) -> Option<i64>, tree: &Path) -> Option<f64> {
    read(tree).and_then(|millis| millis.to_string().parse().ok())
}
