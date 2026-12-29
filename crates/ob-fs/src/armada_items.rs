//! The items of an armada, as much as is read to tell whether one can still land.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

/// Each item of `<meta>/armada/<name>.json` by `repo#id`, true for a stalled one. None when the file cannot be read.
#[must_use]
pub fn armada_items(meta: &Path, name: &str) -> Option<BTreeMap<String, bool>> {
    let bytes = std::fs::read(meta.join("armada").join(format!("{name}.json"))).ok()?;
    let armada: Value = serde_json::from_slice(&bytes).ok()?;
    let items = armada.get("items")?.as_array()?;

    Some(
        items
            .iter()
            .filter_map(|item| {
                let text = |key| item.get(key)?.as_str();
                let key = format!("{}#{}", text("repo")?, text("id")?);

                Some((key, text("status") == Some("stalled")))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn items_are_keyed_by_repo_and_id_and_say_which_are_stalled() {
        let meta = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(meta.path().join("armada")).unwrap();
        std::fs::write(
            meta.path().join("armada/night.json"),
            r#"{"items":[{"repo":"app","id":"7","status":"stalled"},{"repo":"app","id":"8","status":"ready"}]}"#,
        )
        .unwrap();

        assert_eq!(
            [
                armada_items(meta.path(), "night"),
                armada_items(meta.path(), "none")
            ],
            [
                Some(BTreeMap::from([
                    ("app#7".to_owned(), true),
                    ("app#8".to_owned(), false)
                ])),
                None
            ]
        );
    }
}
