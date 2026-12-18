//! `overbridge mods rm <name>`: remove a mod's folder, or only the link to a linked one, and drop it from the marketplace.

use std::fs;
use std::path::Path;

use crate::failure::Failure;
use crate::folder::{exists_or_is_link, is_link, valid_name};
use crate::market::{Change, rewrite};

/// Remove `name` from the mods folder `dir`: the line to print.
pub(crate) fn remove(dir: &Path, name: &str) -> Result<String, Failure> {
    let path = dir.join(name);

    if !valid_name(name) || !exists_or_is_link(&path) {
        return Err(Failure::new(format!(
            "no mod named '{name}' in {}; 'overbridge mods ls' lists them",
            dir.display()
        )));
    }
    let linked = is_link(&path);
    let removed = if linked || !path.is_dir() {
        fs::remove_file(&path)
    } else {
        fs::remove_dir_all(&path)
    };

    removed.map_err(|err| Failure::new(err.to_string()))?;
    rewrite(
        dir,
        &Change {
            add: &[],
            drop: &[name.to_owned()],
        },
    )?;

    Ok(if linked {
        format!(
            "removed the link {} (its target is untouched)",
            path.display()
        )
    } else {
        format!("removed {}", path.display())
    })
}
