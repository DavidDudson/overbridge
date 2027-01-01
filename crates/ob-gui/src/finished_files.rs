//! The files each layer of a finished workspace changed, as its Diff section lists them.

use ob_diff::{FileDiff, LineKind, parse_diff};
use ob_gui_views::plain;
use ob_proto::gui::{DiffView, RepoDiff};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayerFiles {
    /// The repo with its PR or branch.
    pub(crate) label: String,
    /// Why it could not be read.
    pub(crate) error: Option<String>,
    pub(crate) files: Vec<FileRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileRow {
    pub(crate) path: String,
    pub(crate) added: usize,
    pub(crate) removed: usize,
}

fn row(file: &FileDiff) -> FileRow {
    let count = |wanted: LineKind| {
        file.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == wanted)
            .count()
    };

    FileRow {
        path: plain(&file.path),
        added: count(LineKind::Added),
        removed: count(LineKind::Removed),
    }
}

fn layer(repo: &RepoDiff) -> LayerFiles {
    let (files, broken) = match parse_diff(&repo.diff) {
        Ok(files) => (files.iter().map(row).collect(), None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };

    LayerFiles {
        label: plain(&repo.repo),
        error: repo.error.as_deref().map(plain).or(broken),
        files,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    /// Why there is no layer at all.
    pub(crate) note: Option<String>,
    pub(crate) layers: Vec<LayerFiles>,
}

pub(crate) fn listed(view: &DiffView) -> Listed {
    Listed {
        note: view.note.as_deref().map(plain),
        layers: view.repos.iter().map(layer).collect(),
    }
}

/// How many files the layers hold; none is said while any layer could not be read.
pub(crate) fn file_count(layers: &[LayerFiles]) -> Option<usize> {
    let read = !layers.is_empty() && layers.iter().all(|layer| layer.error.is_none());

    read.then(|| layers.iter().map(|layer| layer.files.len()).sum())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn each_layer_lists_its_files_or_says_why_and_an_unread_one_leaves_no_count() {
        let view: DiffView = serde_json::from_value(serde_json::json!({ "repos": [
            { "repo": "app #14", "diff": "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,3 @@\n x\n-y\n+z\n+w\n" },
            { "repo": "web kept", "diff": "", "error": "branch kept is gone" }
        ]}))
        .expect("a view");

        let layers = listed(&view).layers;

        let app = FileRow {
            path: "a.rs".to_owned(),
            added: 2,
            removed: 1,
        };
        assert_eq!(
            layers,
            [
                LayerFiles {
                    label: "app #14".to_owned(),
                    error: None,
                    files: vec![app],
                },
                LayerFiles {
                    label: "web kept".to_owned(),
                    error: Some("branch kept is gone".to_owned()),
                    files: Vec::new(),
                },
            ]
        );
        assert_eq!(
            (file_count(&layers), file_count(&layers[..1])),
            (None, Some(1))
        );
    }
}
