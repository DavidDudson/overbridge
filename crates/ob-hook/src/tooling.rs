//! `<meta>/agent/<ws>.tooling/`: one empty file per running Bash call that is not a check (`markTooling`, `clearTooling`).

use std::fs;
use std::path::{Path, PathBuf};

use crate::util::plain_dir;

fn dir(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.tooling"))
}

/// A tool call id as a file name: `[^A-Za-z0-9_-]` becomes `_`, at most 100 characters, `_` when empty.
pub(crate) fn marker_name(id: &str) -> String {
    let name: String = id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .take(100)
        .collect();

    if name.is_empty() {
        "_".to_owned()
    } else {
        name
    }
}

/// Mark Bash call `id` as running for `ws`.
pub(crate) fn mark(meta: &Path, ws: &str, id: &str) -> std::io::Result<()> {
    let dir = dir(meta, ws);

    plain_dir(&dir)?;
    fs::write(dir.join(marker_name(id)), "")
}

/// Clear every mark of `ws`.
pub(crate) fn clear_all(meta: &Path, ws: &str) {
    drop(fs::remove_dir_all(dir(meta, ws)));
}

/// Clear the mark of call `id`.
pub(crate) fn clear(meta: &Path, ws: &str, id: &str) {
    drop(fs::remove_file(dir(meta, ws).join(marker_name(id))));
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("toolu_01", "toolu_01")]
    #[case("a/b c", "a_b_c")]
    #[case("", "_")]
    fn names(#[case] id: &str, #[case] want: &str) {
        assert_eq!(marker_name(id), want);
    }

    #[test]
    fn a_call_is_marked_and_cleared() {
        let meta = tempfile::tempdir().unwrap();

        mark(meta.path(), "w", "t1").unwrap();
        assert!(dir(meta.path(), "w").join("t1").exists(), "marked");
        clear(meta.path(), "w", "t1");
        assert!(!dir(meta.path(), "w").join("t1").exists(), "cleared");
    }
}
