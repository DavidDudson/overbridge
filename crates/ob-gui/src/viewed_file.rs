//! The viewed marks of both reviews, kept across restarts in `<root>/.overbridge/gui-viewed.json`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ob_gui_diff_gpui::{Seen, Viewed};
use serde::{Deserialize, Serialize};

/// The reviews marked least recently are dropped past this.
const REVIEWS: usize = 200;

#[derive(Serialize, Deserialize)]
struct Review {
    review: String,
    seen: BTreeSet<Seen>,
}

/// Oldest mark first.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    reviews: Vec<Review>,
}

fn file(root: &Path) -> PathBuf {
    root.join(".overbridge").join("gui-viewed.json")
}

/// A missing or unreadable file holds no marks.
fn read(root: &Path) -> Saved {
    ob_fs::read_json(&file(root))
        .unwrap_or_else(|error| {
            log::warn!("viewed marks not read: {error}");
            None
        })
        .unwrap_or_default()
}

pub(crate) fn load(root: &Path) -> Viewed {
    read(root)
        .reviews
        .into_iter()
        .map(|found| (found.review, found.seen))
        .collect()
}

/// Replaces the marks of one review, leaving the others as the file has them.
pub(crate) fn keep(root: &Path, review: &str, seen: BTreeSet<Seen>) {
    let mut saved = read(root);
    saved.reviews.retain(|found| found.review != review);
    if !seen.is_empty() {
        saved.reviews.push(Review {
            review: review.to_owned(),
            seen,
        });
    }
    let past = saved.reviews.len().saturating_sub(REVIEWS);
    saved.reviews.drain(..past);
    if let Err(error) = ob_fs::write_json(&file(root), &saved) {
        log::warn!("viewed marks not saved: {error}");
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn seen(file: &str) -> BTreeSet<Seen> {
        BTreeSet::from([Seen {
            repo: String::new(),
            file: file.to_owned(),
            hash: 7,
            copy: 0,
        }])
    }

    #[test]
    fn marks_load_again_by_review_and_an_emptied_review_leaves_the_file() {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        keep(root.path(), "pr:a/b#1", seen("a.rs"));
        keep(root.path(), "ws:w", seen("w.rs"));
        keep(root.path(), "pr:a/b#1", seen("b.rs"));
        let both = load(root.path());
        keep(root.path(), "ws:w", BTreeSet::new());
        let one = load(root.path());

        assert_eq!(
            (both, one),
            (
                Viewed::from([
                    ("pr:a/b#1".to_owned(), seen("b.rs")),
                    ("ws:w".to_owned(), seen("w.rs")),
                ]),
                Viewed::from([("pr:a/b#1".to_owned(), seen("b.rs"))]),
            )
        );
    }
}
