//! The user's level mapping, kept in `<meta>/level-mapping.json`. The work list reads apply it.

use std::path::Path;

use ob_fs::{FsError, write_json};
use ob_proto::gui::LevelMapping;

pub const FILE: &str = "level-mapping.json";

const USAGE: &str = "usage: overbridge worklist levels <mapping-json>";

#[derive(Debug, thiserror::Error)]
pub enum LevelsError {
    #[error("{USAGE}")]
    Usage,
    #[error("not a level mapping: {0}")]
    Mapping(#[from] serde_json::Error),
    #[error("could not save the mapping: {0}")]
    Folder(#[from] std::io::Error),
    #[error("could not save the mapping: {0}")]
    Save(#[from] FsError),
}

/// `worklist levels <mapping-json>`: replaces the saved mapping. An empty one restores the built-in rules.
///
/// # Errors
/// The words are wrong, the text is not a mapping, or the file cannot be written.
pub fn run(meta: &Path, args: &[&str]) -> Result<String, LevelsError> {
    let [text] = *args else {
        return Err(LevelsError::Usage);
    };
    let next = serde_json::to_value(serde_json::from_str::<LevelMapping>(text)?)?;

    std::fs::create_dir_all(meta)?;
    write_json(&meta.join(FILE), &next)?;

    Ok(String::new())
}

/// The mapping held under `meta`; the built-in rules when the file is absent or does not read.
#[must_use]
pub fn read(meta: &Path) -> LevelMapping {
    std::fs::read(meta.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_mapping_reads_back() {
        let meta = tempfile::tempdir().expect("dir");
        let text = r#"{"github":{"epic":["Feature"]},"priority":{"p0":["sev-1"]}}"#;

        run(meta.path(), &[text]).expect("saved");

        let held = read(meta.path());
        assert_eq!(
            (
                held.github.level_of("feature"),
                held.priority_of(&["Sev-1"])
            ),
            (Some("epic"), Some(0))
        );
    }

    #[test]
    fn saving_replaces_a_file_that_does_not_parse() {
        let meta = tempfile::tempdir().expect("dir");
        std::fs::write(meta.path().join(FILE), "{,").expect("broken");

        run(meta.path(), &[r#"{"jira":{"task":["Chore"]}}"#]).expect("saved");

        assert_eq!(read(meta.path()).jira.task, ["Chore"]);
    }

    #[test]
    fn an_unknown_key_is_refused_and_keeps_the_file() {
        let meta = tempfile::tempdir().expect("dir");
        run(meta.path(), &[r#"{"jira":{"task":["Chore"]}}"#]).expect("saved");

        let refused = run(meta.path(), &[r#"{"gitlab":{}}"#]);

        assert!(matches!(refused, Err(LevelsError::Mapping(_))));
        assert_eq!(read(meta.path()).jira.task, ["Chore"]);
    }
}
