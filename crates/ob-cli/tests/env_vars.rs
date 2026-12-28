//! The environment variable registry against its frozen page and the names in the crates' source.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use ob_cli::env_vars::{INTERNAL, SET_BY_YOU, SET_FOR_COMMANDS, page};
use pretty_assertions::assert_eq;

#[test]
fn the_frozen_page_matches_the_registry() {
    assert_eq!(
        page(),
        include_str!("golden/env-vars.md"),
        "write the new page to tests/golden/env-vars.md"
    );
}

#[test]
fn every_variable_in_the_source_is_registered_and_every_registered_one_is_used() -> io::Result<()> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut used = BTreeSet::new();
    for entry in std::fs::read_dir(crates)? {
        scan(&entry?.path().join("src"), &mut used)?;
    }
    let registered: BTreeSet<String> = SET_BY_YOU
        .iter()
        .chain(SET_FOR_COMMANDS)
        .map(|var| var.name)
        .chain(INTERNAL.iter().copied())
        .map(str::to_owned)
        .collect();

    assert_eq!(
        used.difference(&registered).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "add them to env_vars.rs"
    );
    assert_eq!(
        registered.difference(&used).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "remove them from env_vars.rs"
    );
    Ok(())
}

/// Adds the variable names in the Rust files under `dir`, the registry itself aside.
fn scan(dir: &Path, names: &mut BTreeSet<String>) -> io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            scan(&path, names)?;
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && !path.ends_with("ob-cli/src/env_vars.rs")
        {
            let text = std::fs::read_to_string(&path)?;
            names.extend(
                text.split(|letter: char| {
                    !(letter.is_ascii_uppercase() || letter.is_ascii_digit() || letter == '_')
                })
                .filter(|word| word.starts_with("OVERBRIDGE_") || word.starts_with("OB_GUI_"))
                .filter(|word| !word.ends_with('_'))
                .map(str::to_owned),
            );
        }
    }
    Ok(())
}
