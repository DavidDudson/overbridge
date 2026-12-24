//! Depend on this only from `[dev-dependencies]`.

pub mod laws;

use std::path::{Path, PathBuf};

use serde_json::Value;
use tempfile::TempDir;

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Under `proto/fixtures`.
#[must_use]
pub fn fixture(rel: &str) -> PathBuf {
    repo_root().join("proto").join("fixtures").join(rel)
}

/// # Errors
/// The file cannot be read or is not valid JSON; the text names the path.
pub fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
    serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))
}

/// Removed on drop.
///
/// # Errors
/// The folder cannot be created.
pub fn temp_dir() -> Result<TempDir, String> {
    tempfile::tempdir().map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn repo_root_holds_the_workspace_manifest() {
        assert!(
            repo_root().join("Cargo.toml").is_file(),
            "root: {}",
            repo_root().display()
        );
    }

    #[test]
    fn read_json_round_trips_and_names_bad_paths() {
        let dir = temp_dir().unwrap();
        let path = dir.path().join("a.json");
        std::fs::write(&path, r#"{"a":1}"#).unwrap();
        assert_eq!(read_json(&path).unwrap(), serde_json::json!({"a": 1}));
        let err = read_json(&dir.path().join("missing.json")).unwrap_err();
        assert!(err.contains("missing.json"), "error names the file: {err}");
    }
}
