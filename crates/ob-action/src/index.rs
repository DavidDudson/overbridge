//! Which changes of a `HEAD`-to-worktree hunk the index holds.

use ob_proto::gui::{FileIndex, Span};

const fn last(span: Span) -> u32 {
    let more = if span.len == 0 {
        1
    } else {
        span.len.saturating_sub(1)
    };
    span.start.saturating_add(more)
}

const fn touches(one: Span, other: Span) -> bool {
    one.start <= last(other) && other.start <= last(one)
}

/// The old and new side of a `@@ -a,b +c,d @@` header.
fn spans(header: &str) -> Option<(Span, Span)> {
    let mut words = header.strip_prefix("@@ -")?.split(' ');
    let span = |word: &str| {
        let (start, len) = word.split_once(',').unwrap_or((word, "1"));
        Some(Span {
            start: start.parse().ok()?,
            len: len.parse().ok()?,
        })
    };
    let old = span(words.next()?)?;
    let new = span(words.next()?.strip_prefix('+')?)?;
    Some((old, new))
}

/// One file of a `git diff`: the lines before its first hunk, and each hunk with its header.
#[derive(Debug, PartialEq, Eq)]
struct Section<'a> {
    head: &'a str,
    hunks: Vec<&'a str>,
}

impl<'a> Section<'a> {
    fn path(&self) -> Option<&'a str> {
        let named = |prefix| {
            self.head
                .lines()
                .find_map(|line| line.strip_prefix(prefix))
                .map(|path| path.trim_end_matches('\t'))
        };
        named("+++ b/").or_else(|| named("--- a/"))
    }
}

/// Cuts `text` before each line that starts with `mark`; what comes before the first is dropped.
fn cut<'a>(text: &'a str, mark: &str) -> Vec<&'a str> {
    let starts: Vec<usize> = text
        .match_indices(mark)
        .map(|(at, _)| at)
        .filter(|at| *at == 0 || text.as_bytes().get(at.saturating_sub(1)) == Some(&b'\n'))
        .collect();
    let ends = starts.iter().copied().skip(1).chain([text.len()]);
    starts
        .iter()
        .copied()
        .zip(ends)
        .filter_map(|(start, end)| text.get(start..end))
        .collect()
}

fn sections(diff: &str) -> impl Iterator<Item = Section<'_>> {
    cut(diff, "diff --git ").into_iter().map(|file| {
        let hunks = cut(file, "@@ ");
        let body: usize = hunks.iter().map(|hunk| hunk.len()).sum();
        Section {
            head: file.get(..file.len().saturating_sub(body)).unwrap_or(file),
            hunks,
        }
    })
}

/// The path a one-file patch changes.
pub(crate) fn patch_path(patch: &str) -> Option<&str> {
    sections(patch).next()?.path()
}

/// Which side of a hunk header two diffs share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    /// `HEAD`, shared with `git diff --cached`.
    Old,
    /// The worktree, shared with plain `git diff`.
    New,
}

impl Side {
    fn of(self, header: &str) -> Option<Span> {
        spans(header).map(|(old, new)| match self {
            Self::Old => old,
            Self::New => new,
        })
    }
}

/// The hunks of `part` (the index against `HEAD` or against the worktree, one file) within `patch`'s, as a patch;
/// `None` when there are none.
pub(crate) fn within(part: &str, patch: &str, side: Side) -> Option<String> {
    let wanted: Vec<Span> = sections(patch)
        .flat_map(|file| file.hunks)
        .filter_map(|hunk| side.of(hunk))
        .collect();
    let file = sections(part).next()?;
    let hunks: String = file
        .hunks
        .iter()
        .filter(|hunk| {
            side.of(hunk)
                .is_some_and(|span| wanted.iter().any(|want| touches(*want, span)))
        })
        .copied()
        .collect();
    (!hunks.is_empty()).then(|| format!("{}{hunks}", file.head))
}

/// What the index holds of one hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkIndex {
    Unstaged,
    Staged,
    Partial,
}

impl HunkIndex {
    /// Of the hunk under `header` in `path`'s diff; a file that `files` does not list has nothing staged.
    #[must_use]
    pub fn of(files: &[FileIndex], path: &str, header: &str) -> Self {
        let Some((file, (old, new))) = files
            .iter()
            .find(|file| file.path == path)
            .zip(spans(header))
        else {
            return Self::Unstaged;
        };
        let any = |spans: &[Span], hunk: Span| spans.iter().any(|span| touches(*span, hunk));
        match (any(&file.staged, old), any(&file.unstaged, new)) {
            (false, _) => Self::Unstaged,
            (true, false) => Self::Staged,
            (true, true) => Self::Partial,
        }
    }
}

/// The files with staged changes, from `-U0` diffs of the index against `HEAD` and against the worktree.
pub(crate) fn files_of(staged: &str, unstaged: &str) -> Vec<FileIndex> {
    let side = |file: &Section<'_>, side: Side| {
        file.hunks.iter().filter_map(|hunk| side.of(hunk)).collect()
    };
    let loose: Vec<Section<'_>> = sections(unstaged).collect();
    sections(staged)
        .filter_map(|file| {
            let path = file.path()?;
            Some(FileIndex {
                path: path.to_owned(),
                staged: side(&file, Side::Old),
                unstaged: loose
                    .iter()
                    .find(|other| other.path() == Some(path))
                    .map_or_else(Vec::new, |other| side(other, Side::New)),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const STAGED: &str = "diff --git a/a b b/a b\n--- a/a b\t\n+++ b/a b\t\n@@ -3 +3 @@\n-c\n+C\n@@ -20,0 +21 @@\n+new\n";
    const LOOSE: &str = "diff --git a/a b b/a b\n--- a/a b\t\n+++ b/a b\t\n@@ -40 +41 @@\n-x\n+X\n@@ -22 +22 @@\n-y\n+Y\n";

    #[rstest]
    #[case::staged("@@ -1,6 +1,6 @@", HunkIndex::Staged)]
    #[case::partial("@@ -18,6 +18,7 @@", HunkIndex::Partial)]
    #[case::untouched("@@ -38,6 +39,6 @@", HunkIndex::Unstaged)]
    fn a_hunk_says_what_the_index_holds_of_it(#[case] header: &str, #[case] state: HunkIndex) {
        let files = files_of(STAGED, LOOSE);

        assert_eq!(HunkIndex::of(&files, "a b", header), state);
    }

    #[test]
    fn only_the_hunks_within_the_patch_are_kept_under_the_file_s_head() {
        let patch = "diff --git a/a b b/a b\n--- a/a b\n+++ b/a b\n@@ -18,6 +18,7 @@\n";

        assert_eq!(
            within(STAGED, patch, Side::Old).as_deref(),
            Some("diff --git a/a b b/a b\n--- a/a b\t\n+++ b/a b\t\n@@ -20,0 +21 @@\n+new\n")
        );
        assert_eq!(
            within(LOOSE, "diff --git a/z b/z\n@@ -90 +90 @@\n", Side::New),
            None
        );
    }
}
