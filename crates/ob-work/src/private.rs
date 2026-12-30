//! The private-information gate as this crate and those above it call it: on from the next major release, under the
//! root `config.yml`.

use std::path::Path;

use ob_private::Refusal;
use ob_private::gate::{self, Gate};

fn run(root: &Path, check: impl FnOnce(&Gate<'_>) -> Result<(), Refusal>) -> Result<(), String> {
    if !ob_proc::next_major() {
        return Ok(());
    }
    let config = ob_config::load_root_layers(&root.join("config.yml"))
        .map(|layers| layers.to_json().clone())
        .map_err(|why| why.to_string());

    gate::here(root, config, check).map_err(|why| why.to_string())
}

/// Text bound for `slug`, as (field, text).
///
/// # Errors
/// What the gate refuses.
pub fn fields(root: &Path, slug: Option<&str>, fields: &[(&str, &str)]) -> Result<(), String> {
    run(root, |gate| gate.check(slug, fields))
}

/// A file uploaded to `slug`.
///
/// # Errors
/// What the gate refuses.
pub fn file(root: &Path, slug: &str, path: &Path) -> Result<(), String> {
    run(root, |gate| gate.check_file(Some(slug), path))
}

/// The words after `gh`, run in `dir`.
///
/// # Errors
/// What the gate refuses.
pub fn gh(root: &Path, args: &[&str], dir: &Path, stdin: Option<&str>) -> Result<(), String> {
    run(root, |gate| gate.check_gh(args, dir, stdin))
}

/// The workspaces root, for a caller that was handed none.
///
/// # Errors
/// Neither `OVERBRIDGE_ROOT` nor `HOME` is set.
pub fn root() -> Result<std::path::PathBuf, String> {
    ob_fs::find_root(
        std::env::var_os("OVERBRIDGE_ROOT").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
    .ok_or_else(|| "refused: no workspaces root to read the config from".to_owned())
}

/// [`gh`] under [`root`].
///
/// # Errors
/// As [`gh`] and [`root`].
pub fn gh_here(args: &[&str], dir: &Path) -> Result<(), String> {
    if !ob_proc::next_major() {
        return Ok(());
    }

    gh(&root()?, args, dir, None)
}
