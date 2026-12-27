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

impl Section<'_> {
    fn path(&self) -> Option<String> {
        let named = |mark, prefix| {
            self.head
                .lines()
                .filter_map(|line| line.strip_prefix(mark))
                .map(unquoted)
                .find_map(|path| path.strip_prefix(prefix).map(str::to_owned))
        };
        named("+++ ", "b/").or_else(|| named("--- ", "a/"))
    }
}

/// A path as git writes it: C-quoted when it holds a quote, a backslash or a control byte.
fn unquoted(text: &str) -> String {
    let text = text.trim_end_matches('\t');
    let Some(body) = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return text.to_owned();
    };
    let mut chars = body.chars();
    std::iter::from_fn(|| match chars.next()? {
        '\\' => chars.next().map(|escape| match escape {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            other => other,
        }),
        plain => Some(plain),
    })
    .collect()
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
pub(crate) fn patch_path(patch: &str) -> Option<String> {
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

/// The changed line runs of a hunk on one side, as half-open line boundaries; an empty run is an insert point.
fn runs(hunk: &str, side: Side) -> Vec<(u32, u32)> {
    let Some(span) = side.of(hunk) else {
        return Vec::new();
    };
    let (held, other) = match side {
        Side::Old => ('-', '+'),
        Side::New => ('+', '-'),
    };
    let first = if span.len == 0 {
        span.start
    } else {
        span.start.saturating_sub(1)
    };
    let (_, open, mut done) =
        hunk.lines()
            .skip(1)
            .fold((first, None, Vec::new()), |(at, open, mut done), line| {
                let mark = line.chars().next();
                if mark == Some(held) {
                    let next = at.saturating_add(1);
                    (next, Some((open.map_or(at, |(lo, _)| lo), next)), done)
                } else if mark == Some(other) {
                    (at, open.or(Some((at, at))), done)
                } else if matches!(mark, Some(' ') | None) {
                    done.extend(open);
                    (at.saturating_add(1), None, done)
                } else {
                    (at, open, done)
                }
            });
    done.extend(open);
    done
}

const fn overlaps(one: (u32, u32), other: (u32, u32)) -> bool {
    if one.0 == one.1 || other.0 == other.1 {
        one.0 <= other.1 && other.0 <= one.1
    } else {
        one.0 < other.1 && other.0 < one.1
    }
}

/// A hunk of the index also changes lines the patch does not.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Inseparable;

/// The hunks of `part` (the index against `HEAD` or against the worktree, one file) that change lines `patch` changes,
/// as a patch without the file's mode change; `None` when there are none.
pub(crate) fn within(part: &str, patch: &str, side: Side) -> Result<Option<String>, Inseparable> {
    let wanted: Vec<(u32, u32)> = sections(patch)
        .flat_map(|file| file.hunks)
        .flat_map(|hunk| runs(hunk, side))
        .collect();
    let Some(file) = sections(part).next() else {
        return Ok(None);
    };
    let picked: Vec<(&str, Vec<(u32, u32)>)> = file
        .hunks
        .iter()
        .map(|hunk| (*hunk, runs(hunk, side)))
        .filter(|(_, held)| {
            held.iter()
                .any(|run| wanted.iter().any(|want| overlaps(*want, *run)))
        })
        .collect();
    let covered = |run: &(u32, u32)| wanted.iter().any(|want| want.0 <= run.0 && run.1 <= want.1);
    if !picked.iter().all(|(_, held)| held.iter().all(covered)) {
        return Err(Inseparable);
    }
    let head: String = file
        .head
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("old mode ") && !line.starts_with("new mode "))
        .collect();
    let hunks: String = picked.iter().map(|(hunk, _)| *hunk).collect();
    Ok((!hunks.is_empty()).then(|| format!("{head}{hunks}")))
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
                staged: side(&file, Side::Old),
                unstaged: loose
                    .iter()
                    .find(|other| other.path().as_ref() == Some(&path))
                    .map_or_else(Vec::new, |other| side(other, Side::New)),
                path,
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

    /// A hunk of `HEAD` lines 10-16 that changes line 13.
    const ONE_LINE: &str =
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -10,7 +10,7 @@\n a\n b\n c\n-d\n+D\n e\n f\n g\n";
    const HEAD: &str = "diff --git a/f b/f\nold mode 100644\nnew mode 100755\n--- a/f\n+++ b/f\n";

    #[rstest]
    #[case::same_line(
        "@@ -13 +13 @@\n-d\n+D\n",
        Ok(Some("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -13 +13 @@\n-d\n+D\n"))
    )]
    #[case::after_a_blank_line_git_left_bare(
        "@@ -12,2 +12,2 @@\n\n-d\n+D\n",
        Ok(Some("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -12,2 +12,2 @@\n\n-d\n+D\n"))
    )]
    #[case::context_only("@@ -15 +15 @@\n-f\n+F\n", Ok(None))]
    #[case::reaching_past_it("@@ -13,3 +13,3 @@\n-d\n-e\n-f\n+D\n+E\n+F\n", Err(Inseparable))]
    #[case::merged_with_a_neighbour(
        "@@ -13,4 +13,4 @@\n-d\n+D\n e\n f\n-g\n+G\n",
        Err(Inseparable)
    )]
    fn only_index_changes_on_the_patch_s_lines_move(
        #[case] hunk: &str,
        #[case] expected: Result<Option<&str>, Inseparable>,
    ) {
        let part = format!("{HEAD}{hunk}");

        assert_eq!(
            within(&part, ONE_LINE, Side::Old),
            expected.map(|part| part.map(str::to_owned))
        );
    }

    #[test]
    fn a_quoted_path_reads_as_git_named_the_file() {
        assert_eq!(
            patch_path("diff --git x y\n--- \"a/q\\\"t\"\n+++ \"b/q\\\"t\"\n").as_deref(),
            Some("q\"t")
        );
    }
}
