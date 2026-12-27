//! The window layout, kept across restarts in `<root>/.overbridge/gui-layout.json`.

use std::path::{Path, PathBuf};

use crate::layout::Split;

fn file(root: &Path) -> PathBuf {
    root.join(".overbridge").join("gui-layout.json")
}

/// A missing or unreadable file is the default.
pub(crate) fn load(root: &Path) -> Split {
    ob_fs::read_json(&file(root))
        .unwrap_or_else(|error| {
            log::warn!("layout not read: {error}");
            None
        })
        .unwrap_or_default()
}

pub(crate) fn save(root: &Path, split: Split) {
    if let Err(error) = ob_fs::write_json(&file(root), &split) {
        log::warn!("layout not saved: {error}");
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_saved_split_loads_again_and_a_bad_file_is_the_default() {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let split = Split::dragged(500.0, 1000.0);

        let missing = load(root.path());
        save(root.path(), split);
        let saved = load(root.path());
        std::fs::write(file(root.path()), r#"{"diff":0.5}"#).expect("writes");
        let before_sides = load(root.path());
        std::fs::write(file(root.path()), "{").expect("writes");
        let bad = load(root.path());

        assert_eq!(
            (missing, saved, before_sides, bad),
            (Split::default(), split, split, Split::default())
        );
    }
}
