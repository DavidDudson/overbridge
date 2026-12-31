//! A comment keeps the line's path, side, number and text: a re-parsed diff finds it by text when the number moved, and reports it outdated when the text is gone.

use ob_diff::{DiffLine, FileDiff, LineKind};
use ob_diffview::HunkId;
use ob_diffview::flat_line;

use crate::list::{RepoSection, repo_of};

const QUOTED_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub repo: String,
    pub path: String,
    pub side: Side,
    pub no: usize,
    pub text: String,
    pub body: String,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Writing,
    Save,
    Cancel,
}

pub fn type_into(body: &mut String, name: &str, typed: Option<&str>) -> Typed {
    match name {
        "escape" => return Typed::Cancel,
        "enter" => return Typed::Save,
        "backspace" => {
            body.pop();
        }
        _ => body.extend(
            typed
                .into_iter()
                .flat_map(str::chars)
                .filter(|ch| !ch.is_control()),
        ),
    }
    Typed::Writing
}

fn repo_name(repos: &[RepoSection], file: usize) -> &str {
    repo_of(repos, file).map_or("", |repo| repo.name.as_str())
}

impl Comments {
    #[must_use]
    pub fn draft(
        &self,
        files: &[FileDiff],
        repos: &[RepoSection],
        id: HunkId,
        line: usize,
    ) -> Option<Comment> {
        let diff = files.get(id.file)?;
        let found = diff.hunks.get(id.hunk)?.lines.get(line)?;
        let held = self
            .items
            .iter()
            .find(|item| locate(files, repos, item) == Some((id, line)));
        Some(held.cloned().unwrap_or_else(|| Comment {
            repo: repo_name(repos, id.file).to_owned(),
            path: diff.path.clone(),
            side: side_of(found.kind),
            no: found.no,
            text: found.text.clone(),
            body: String::new(),
        }))
    }

    pub fn save(&mut self, mut comment: Comment) {
        let body = comment.body.trim().to_owned();
        comment.body = body;
        let same = |item: &Comment| {
            (&item.repo, &item.path, item.side, item.no, &item.text)
                == (
                    &comment.repo,
                    &comment.path,
                    comment.side,
                    comment.no,
                    &comment.text,
                )
        };
        let held = self.items.iter().position(same);
        if comment.body.is_empty() {
            if let Some(at) = held {
                self.items.remove(at);
            }
        } else if let Some(item) = held.and_then(|at| self.items.get_mut(at)) {
            *item = comment;
        } else {
            self.items.push(comment);
        }
    }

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

    /// In comment order; `None` for an outdated one.
    #[must_use]
    pub fn locate_all(
        &self,
        files: &[FileDiff],
        repos: &[RepoSection],
    ) -> Vec<Option<(HunkId, usize)>> {
        self.items
            .iter()
            .map(|item| locate(files, repos, item))
            .collect()
    }

    pub fn drop_outdated(&mut self, files: &[FileDiff], repos: &[RepoSection]) {
        self.items
            .retain(|item| locate(files, repos, item).is_some());
    }

    pub fn remove_sent(&mut self, sent: &[Comment]) {
        self.items.retain(|item| !sent.contains(item));
    }

    /// The comments as `send --notes` takes them, in the order `request` numbers them.
    #[must_use]
    pub fn notes(&self, files: &[FileDiff], repos: &[RepoSection]) -> String {
        self.items
            .iter()
            .map(|item| {
                let mut note = serde_json::json!({
                    "repo": item.repo,
                    "file": item.path,
                    "line": line_now(files, repos, item).unwrap_or(item.no),
                    "note": item.body,
                });
                if item.side == Side::Old {
                    if let Some(fields) = note.as_object_mut() {
                        fields.insert("left".to_owned(), true.into());
                    }
                }
                note
            })
            .collect::<serde_json::Value>()
            .to_string()
    }

    #[must_use]
    pub fn request(&self, files: &[FileDiff], repos: &[RepoSection]) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        let asks: Vec<String> = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let repo = if item.repo.is_empty() {
                    String::new()
                } else {
                    format!("{}/", item.repo)
                };
                let removed = match item.side {
                    Side::Old => "removed ",
                    Side::New => "",
                };
                let quoted: String = item.text.trim().chars().take(QUOTED_CHARS).collect();
                let found = line_now(files, repos, item);
                let gone = if found.is_none() {
                    " (not in the diff shown)"
                } else {
                    ""
                };
                format!(
                    "({}) {repo}{} {removed}line {}{gone} [{quoted}]: {}",
                    index.saturating_add(1),
                    item.path,
                    found.unwrap_or(item.no),
                    item.body
                )
            })
            .collect();
        Some(flat_line(&format!(
            "The user's comments on the diff. {}",
            asks.join(" ")
        )))
    }
}

fn line_now(files: &[FileDiff], repos: &[RepoSection], item: &Comment) -> Option<usize> {
    let (id, line) = locate(files, repos, item)?;
    let hunk = files.get(id.file)?.hunks.get(id.hunk)?;

    Some(hunk.lines.get(line)?.no)
}

/// Same file, side and text, nearest the old number.
#[must_use]
pub fn locate(
    files: &[FileDiff],
    repos: &[RepoSection],
    comment: &Comment,
) -> Option<(HunkId, usize)> {
    let same_line =
        |text: &DiffLine| side_of(text.kind) == comment.side && text.text == comment.text;
    files
        .iter()
        .enumerate()
        .filter(|(file, diff)| diff.path == comment.path && repo_name(repos, *file) == comment.repo)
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

    /// Ten lines added above.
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
        add(&mut comments, &files(BEFORE), at, 2, "why caps?");
        comments
    }

    fn add(comments: &mut Comments, files: &[FileDiff], id: HunkId, line: usize, body: &str) {
        let mut draft = comments.draft(files, &[], id, line).expect("a line");
        draft.body = body.to_owned();
        comments.save(draft);
    }

    fn bodies(comments: &Comments) -> Vec<&str> {
        comments
            .items()
            .iter()
            .map(|item| item.body.as_str())
            .collect()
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
        let found = comment_on_added_line().locate_all(&files(SHIFTED), &[]);
        assert_eq!(found, vec![Some((HunkId { file: 0, hunk: 0 }, 2))]);
    }

    #[test]
    fn comment_is_outdated_when_its_text_is_gone() {
        assert_eq!(files(REWRITTEN).len(), 1);
        let found = comment_on_added_line().locate_all(&files(REWRITTEN), &[]);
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
        add(&mut comments, &repeated, at, 4, "the last one");
        add(&mut comments, &repeated, at, 3, "the removed one");
        assert_eq!(
            comments.locate_all(&repeated, &[]),
            vec![Some((at, 4)), Some((at, 3))]
        );
    }

    #[test]
    fn remove_drops_only_that_comment() {
        let mut comments = comment_on_added_line();
        let at = HunkId { file: 0, hunk: 0 };
        add(&mut comments, &files(BEFORE), at, 1, "second");
        assert!(comments.remove(0));
        assert_eq!(bodies(&comments), vec!["second"]);
    }

    #[test]
    fn saving_the_same_line_edits_it_and_a_blank_body_removes_it() {
        let mut comments = comment_on_added_line();
        let at = HunkId { file: 0, hunk: 0 };
        let moved = files(SHIFTED);
        let held = comments.draft(&moved, &[], at, 2).map(|draft| draft.body);
        assert_eq!(held.as_deref(), Some("why caps?"));
        add(&mut comments, &moved, at, 2, " lower case ");
        assert_eq!(bodies(&comments), vec!["lower case"]);
        add(&mut comments, &moved, at, 2, "  ");
        assert_eq!(bodies(&comments), Vec::<&str>::new());
    }

    #[test]
    fn a_comment_stays_in_its_own_repo() {
        let both = files(&format!("{BEFORE}{BEFORE}"));
        let repos = ["app", "lib"].map(|name| RepoSection {
            name: name.to_owned(),
            error: None,
            files: 1,
            head: None,
            index: None,
        });
        let at = HunkId { file: 1, hunk: 0 };
        let mut comments = Comments::default();
        let mut draft = comments.draft(&both, &repos, at, 2).expect("a line");
        draft.body = "why caps?".to_owned();
        comments.save(draft);
        assert_eq!(comments.locate_all(&both, &repos), vec![Some((at, 2))]);
        assert_eq!(
            comments.request(&both, &repos).as_deref(),
            Some("The user's comments on the diff. (1) lib/a.rs line 2 [TWO]: why caps?")
        );
    }

    #[test]
    fn the_request_is_one_line_and_names_a_removed_line() {
        let mut comments = Comments::default();
        assert_eq!(comments.request(&[], &[]), None);
        let at = HunkId { file: 0, hunk: 0 };
        add(&mut comments, &files(BEFORE), at, 1, "keep\nthis\u{1b}[2J");
        add(&mut comments, &files(BEFORE), at, 2, "why");
        assert_eq!(
            comments.request(&files(BEFORE), &[]).as_deref(),
            Some(
                "The user's comments on the diff. (1) a.rs removed line 2 [two]: keep this [2J (2) a.rs line 2 [TWO]: why"
            )
        );
    }

    #[test]
    fn typing_fills_the_body_until_enter_or_escape() {
        let mut body = String::new();
        let typed = [
            ("h", Some("H")),
            ("i", Some("i")),
            ("space", Some(" ")),
            ("backspace", None),
            ("shift", None),
        ]
        .map(|(name, text)| type_into(&mut body, name, text));
        assert_eq!((typed, body.as_str()), ([Typed::Writing; 5], "Hi"));
        assert_eq!(type_into(&mut body, "enter", None), Typed::Save);
        assert_eq!(type_into(&mut body, "escape", None), Typed::Cancel);
    }

    #[test]
    fn the_request_names_where_a_line_is_now() {
        let comments = comment_on_added_line();
        assert_eq!(
            comments.request(&files(SHIFTED), &[]).as_deref(),
            Some("The user's comments on the diff. (1) a.rs line 12 [TWO]: why caps?")
        );
        assert_eq!(
            comments.request(&files(REWRITTEN), &[]).as_deref(),
            Some(
                "The user's comments on the diff. (1) a.rs line 2 (not in the diff shown) [TWO]: why caps?"
            )
        );
    }

    #[test]
    fn a_missing_line_has_no_draft_and_a_missing_comment_no_removal() {
        let mut comments = Comments::default();
        let at = |file| HunkId { file, hunk: 0 };
        assert_eq!(comments.draft(&files(BEFORE), &[], at(0), 9), None);
        assert_eq!(comments.draft(&files(BEFORE), &[], at(4), 0), None);
        assert!(!comments.remove(0));
    }
}
