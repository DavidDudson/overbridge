//! Review comments anchored to diff lines. A comment keeps the line's path, side, number and text, so a re-parse of a
//! changed diff finds it again by text when the number moved, and reports it outdated when the text is gone.

use ob_diff::{DiffLine, FileDiff, LineKind};
use ob_diffview::HunkId;

/// Which file of the diff a line number counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

/// A comment on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub path: String,
    pub side: Side,
    pub no: usize,
    pub text: String,
    pub body: String,
}

/// The comments of a review.
#[derive(Debug, Clone, Default)]
pub struct Comments {
    items: Vec<Comment>,
}

const fn side_of(kind: LineKind) -> Side {
    match kind {
        LineKind::Removed => Side::Old,
        LineKind::Added | LineKind::Context => Side::New,
    }
}

impl Comments {
    /// Comments the line `line` of hunk `id`. False when the line is not there or the body is blank.
    pub fn add(&mut self, files: &[FileDiff], id: HunkId, line: usize, body: &str) -> bool {
        if body.trim().is_empty() {
            return false;
        }
        let Some(diff) = files.get(id.file) else {
            return false;
        };
        let Some(found) = diff
            .hunks
            .get(id.hunk)
            .and_then(|hunk| hunk.lines.get(line))
        else {
            return false;
        };
        self.items.push(Comment {
            path: diff.path.clone(),
            side: side_of(found.kind),
            no: found.no,
            text: found.text.clone(),
            body: body.to_owned(),
        });
        true
    }

    /// Removes the comment at `index`.
    pub fn remove(&mut self, index: usize) -> bool {
        if index < self.items.len() {
            self.items.remove(index);
            return true;
        }
        false
    }

    #[must_use]
    pub fn items(&self) -> &[Comment] {
        &self.items
    }

    /// Where each comment is in `files`, in comment order; `None` for an outdated one.
    #[must_use]
    pub fn locate_all(&self, files: &[FileDiff]) -> Vec<Option<(HunkId, usize)>> {
        self.items.iter().map(|item| locate(files, item)).collect()
    }
}

/// The line a comment is on: the line of its file and side with the same text, nearest to the old number.
#[must_use]
pub fn locate(files: &[FileDiff], comment: &Comment) -> Option<(HunkId, usize)> {
    let same_line =
        |text: &DiffLine| side_of(text.kind) == comment.side && text.text == comment.text;
    files
        .iter()
        .enumerate()
        .filter(|(_, diff)| diff.path == comment.path)
        .flat_map(|(file, diff)| {
            diff.hunks
                .iter()
                .enumerate()
                .map(move |(hunk, body)| (HunkId { file, hunk }, body))
        })
        .flat_map(|(id, body)| {
            body.lines
                .iter()
                .enumerate()
                .filter(|(_, text)| same_line(text))
                .map(move |(line, text)| (text.no.abs_diff(comment.no), id, line))
        })
        .min_by_key(|(gap, _, _)| *gap)
        .map(|(_, id, line)| (id, line))
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    fn files(diff: &str) -> Vec<FileDiff> {
        parse_diff(diff).unwrap_or_default()
    }

    const BEFORE: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,3 +1,3 @@
 one
-two
+TWO
 three
";

    /// The same change after ten lines were added above it.
    const SHIFTED: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -11,3 +11,3 @@
 one
-two
+TWO
 three
";

    const REWRITTEN: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,3 +1,3 @@
 one
-two
+Two!
 three
";

    fn comment_on_added_line() -> Comments {
        let mut comments = Comments::default();
        let at = HunkId { file: 0, hunk: 0 };
        assert!(comments.add(&files(BEFORE), at, 2, "why caps?"));
        comments
    }

    #[test]
    fn comment_records_side_number_and_text() {
        let comments = comment_on_added_line();
        let [only] = comments.items() else {
            panic!("one comment");
        };
        assert_eq!(
            (only.side, only.no, only.text.as_str(), only.body.as_str()),
            (Side::New, 2, "TWO", "why caps?")
        );
    }

    #[test]
    fn comment_follows_its_line_when_the_number_moves() {
        let found = comment_on_added_line().locate_all(&files(SHIFTED));
        assert_eq!(found, vec![Some((HunkId { file: 0, hunk: 0 }, 2))]);
    }

    #[test]
    fn comment_is_outdated_when_its_text_is_gone() {
        assert_eq!(files(REWRITTEN).len(), 1);
        let found = comment_on_added_line().locate_all(&files(REWRITTEN));
        assert_eq!(found, vec![None]);
    }

    const REPEATED: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,6 @@
 }
+}
 mid
-}
+}
 end
";

    #[test]
    fn repeated_text_picks_the_line_nearest_its_old_number_on_its_own_side() {
        let repeated = files(REPEATED);
        assert_eq!(repeated.len(), 1);
        let at = HunkId { file: 0, hunk: 0 };
        // lines: 0 ctx "}" no 1, 1 added "}" no 2, 2 ctx mid, 3 removed "}" no 3, 4 added "}" no 4, 5 end
        let mut comments = Comments::default();
        assert!(comments.add(&repeated, at, 4, "the last one"));
        assert!(comments.add(&repeated, at, 3, "the removed one"));
        assert_eq!(
            comments.locate_all(&repeated),
            vec![Some((at, 4)), Some((at, 3))]
        );
    }

    #[test]
    fn remove_drops_only_that_comment() {
        let mut comments = comment_on_added_line();
        let at = HunkId { file: 0, hunk: 0 };
        assert!(comments.add(&files(BEFORE), at, 1, "second"));
        assert!(comments.remove(0));
        let bodies: Vec<&str> = comments
            .items()
            .iter()
            .map(|item| item.body.as_str())
            .collect();
        assert_eq!(bodies, vec!["second"]);
    }

    #[test]
    fn add_refuses_a_missing_line_and_remove_a_missing_comment() {
        let mut comments = Comments::default();
        assert!(!comments.add(&files(BEFORE), HunkId { file: 0, hunk: 0 }, 9, "x"));
        assert!(!comments.add(&files(BEFORE), HunkId { file: 4, hunk: 0 }, 0, "x"));
        assert!(!comments.remove(0));
    }
}
