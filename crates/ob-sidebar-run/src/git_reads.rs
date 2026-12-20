//! The catalog and git reads behind the listing's stack layers and the card and finish facts.

use std::path::Path;

use ob_stacks::{Stack, StackError, containing, local_stacks};

/// The branches of the multi-layer stack `branch` sits in; none when it sits in no stack.
///
/// An unreadable catalog reads as none, so the workspace is not taken for a holder of a branch it may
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

/// The branches of the stack `branch` of `repo` sits in, read from the catalogs under `root`.
#[must_use]
pub fn stack_layers(root: &Path, repo: &str, branch: &str) -> Vec<String> {
    layers_of(local_stacks(root, repo), branch)
}

/// The default branch `repos_toml` registers for `repo`, if it names one.
#[must_use]
pub fn registered_branch(repos_toml: &str, repo: &str) -> Option<String> {
    let table: toml::Table = repos_toml.parse().ok()?;

    table
        .get("repos")?
        .get(repo)?
        .get("default_branch")?
        .as_str()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// A repo's default branch: the registered one, else what `probe` finds in the bare clone.
#[must_use]
pub fn base_branch(
    registered: Option<String>,
    probe: impl FnOnce() -> Option<String>,
) -> Option<String> {
    registered.or_else(probe).filter(|name| !name.is_empty())
}

/// When a worktree's HEAD was committed, in epoch ms, from a reader of git's answer.
#[must_use]
pub fn head_time(read: impl Fn(&Path) -> Option<i64>, tree: &Path) -> Option<f64> {
    read(tree).and_then(|millis| millis.to_string().parse().ok())
}
