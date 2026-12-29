//! Which changes of a `HEAD`-to-worktree hunk the index holds.

use std::collections::BTreeMap;

use super::{FileIndex, Span};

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
    let mut bytes = body.bytes();
    let decoded: Vec<u8> = std::iter::from_fn(|| match bytes.next()? {
        b'\\' => bytes.next().map(|escape| match escape {
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            b'0'..=b'7' => bytes
                .by_ref()
                .take(2)
                .fold(escape.wrapping_sub(b'0'), |sum, digit| {
                    sum.wrapping_mul(8).wrapping_add(digit.wrapping_sub(b'0'))
                }),
            other => other,
        }),
        plain => Some(plain),
    })
    .collect();
    String::from_utf8_lossy(&decoded).into_owned()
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
#[must_use]
pub fn patch_path(patch: &str) -> Option<String> {
    sections(patch).next()?.path()
}

/// Which side of a hunk header two diffs share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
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

/// Changed lines next to each other, as half-open line boundaries on one side; an empty run is an insert point.
#[derive(Debug)]
struct Run<'a> {
    lo: u32,
    hi: u32,
    /// The run's lines from the other side.
    other: Vec<&'a str>,
}

impl Run<'_> {
    const fn at(line: u32) -> Self {
        Self {
            lo: line,
            hi: line,
            other: Vec::new(),
        }
    }

    const fn bounds(&self) -> (u32, u32) {
        (self.lo, self.hi)
    }
}

/// The boundaries a header's span covers.
const fn bounds(span: Span) -> (u32, u32) {
    let first = if span.len == 0 {
        span.start
    } else {
        span.start.saturating_sub(1)
    };
    (first, first.saturating_add(span.len))
}

/// The changed line runs of a hunk on one side.
fn runs(hunk: &str, side: Side) -> Vec<Run<'_>> {
    let Some(span) = side.of(hunk) else {
        return Vec::new();
    };
    let (held, other) = match side {
        Side::Old => ('-', '+'),
        Side::New => ('+', '-'),
    };
    let (_, open, mut done) = hunk.lines().skip(1).fold(
        (bounds(span).0, None::<Run<'_>>, Vec::new()),
        |(at, open, mut done), line| {
            let mark = line.chars().next();
            if mark == Some(held) {
                let mut run = open.unwrap_or_else(|| Run::at(at));
                run.hi = at.saturating_add(1);
                (run.hi, Some(run), done)
            } else if mark == Some(other) {
                let mut run = open.unwrap_or_else(|| Run::at(at));
                run.other.push(line);
                (at, Some(run), done)
            } else if matches!(mark, Some(' ') | None) {
                done.extend(open);
                (at.saturating_add(1), None, done)
            } else {
                (at, open, done)
            }
        },
    );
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inseparable;

/// The hunks of `part` (the index against `HEAD` or against the worktree, one file) that change lines `patch` changes,
/// as a patch without the file's mode change; `None` when there are none.
/// # Errors
///
/// [`Inseparable`] when such a hunk also changes other lines.
pub fn within(part: &str, patch: &str, side: Side) -> Result<Option<String>, Inseparable> {
    let wanted: Vec<Run<'_>> = sections(patch)
        .flat_map(|file| file.hunks)
        .flat_map(|hunk| runs(hunk, side))
        .collect();
    let Some(file) = sections(part).next() else {
        return Ok(None);
    };
    let picked: Vec<(&str, Vec<Run<'_>>)> = file
        .hunks
        .iter()
        .map(|hunk| (*hunk, runs(hunk, side)))
        .filter(|(_, held)| {
            held.iter().any(|run| {
                wanted
                    .iter()
                    .any(|want| overlaps(want.bounds(), run.bounds()))
            })
        })
        .collect();
    // An insert point at the edge of a changed run is another change unless the patch shows its lines.
    let covered = |run: &Run<'_>| {
        wanted.iter().any(|want| {
            want.lo <= run.lo
                && run.hi <= want.hi
                && (run.lo < run.hi
                    || want.lo == want.hi
                    || run.other.iter().all(|line| want.other.contains(line)))
        })
    };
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
    /// Of `hunk` (its header and lines) in `path`'s diff; a file that `files` does not list has nothing staged.
    #[must_use]
    pub fn of(files: &[FileIndex], path: &str, hunk: &str) -> Self {
        let Some(file) = files.iter().find(|file| file.path == path) else {
            return Self::Unstaged;
        };
        let any = |spans: &[Span], side| {
            runs(hunk, side).iter().any(|run| {
                spans
                    .iter()
                    .any(|span| overlaps(run.bounds(), bounds(*span)))
            })
        };
        match (any(&file.staged, Side::Old), any(&file.unstaged, Side::New)) {
            (false, _) => Self::Unstaged,
            (true, false) => Self::Staged,
            (true, true) => Self::Partial,
        }
    }
}

/// The files with staged changes, from `-U0` diffs of the index against `HEAD` and against the worktree.
#[must_use]
pub fn files_of(staged: &str, unstaged: &str) -> Vec<FileIndex> {
    let side = |file: &Section<'_>, side: Side| {
        file.hunks.iter().filter_map(|hunk| side.of(hunk)).collect()
    };
    let loose: BTreeMap<String, Section<'_>> = sections(unstaged)
        .filter_map(|file| Some((file.path()?, file)))
        .collect();
    sections(staged)
        .filter_map(|file| {
            let path = file.path()?;
            Some(FileIndex {
                staged: side(&file, Side::Old),
                unstaged: loose
                    .get(&path)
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
    #[case::staged("@@ -1,6 +1,6 @@\n a\n b\n-c\n+C\n", HunkIndex::Staged)]
    #[case::partial("@@ -18,6 +18,7 @@\n a\n b\n c\n+new\n-y\n+Z\n", HunkIndex::Partial)]
    #[case::staged_only_in_context(
        "@@ -1,6 +1,6 @@\n a\n b\n c\n d\n-e\n+E\n",
        HunkIndex::Unstaged
    )]
    #[case::untouched("@@ -38,6 +39,6 @@\n a\n-b\n+B\n", HunkIndex::Unstaged)]
    fn a_hunk_says_what_the_index_holds_of_it(#[case] hunk: &str, #[case] state: HunkIndex) {
        let files = files_of(STAGED, LOOSE);

        assert_eq!(HunkIndex::of(&files, "a b", hunk), state);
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
    #[case::inserted_beside_it_and_hidden("@@ -13,0 +14 @@\n+hidden\n", Err(Inseparable))]
    #[case::inserted_beside_it_and_shown(
        "@@ -13,0 +14 @@\n+D\n",
        Ok(Some("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -13,0 +14 @@\n+D\n"))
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
        assert_eq!(
            patch_path("diff --git x y\n+++ \"b/\\a\\001\\303\\251\"\n").as_deref(),
            Some("\x07\x01é")
        );
    }
}
