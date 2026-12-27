//! Where the last change to a file's diff landed, which following an edit jumps to.

use ob_diff::{DiffLine, FileDiff, LineKind};

fn lines(file: &FileDiff) -> impl Iterator<Item = &DiffLine> {
    file.hunks.iter().flat_map(|hunk| &hunk.lines)
}

fn changed(file: &FileDiff) -> impl Iterator<Item = &DiffLine> {
    lines(file).filter(|line| line.kind != LineKind::Context)
}

fn same(one: &DiffLine, other: &DiffLine) -> bool {
    one.kind == other.kind && one.text == other.text
}

fn agreeing<'a>(
    old: impl Iterator<Item = &'a DiffLine>,
    new: impl Iterator<Item = &'a DiffLine>,
) -> usize {
    old.zip(new)
        .take_while(|(one, other)| same(one, other))
        .count()
}

/// The first changed line of `new` that `old` does not have in its place. An edit that only takes a change
/// back leaves none, so the line where the two diffs part stands in.
pub(crate) fn edited_line(old: Option<&FileDiff>, new: &FileDiff) -> Option<(LineKind, usize)> {
    let kept = old.map_or(0, |old| agreeing(changed(old), changed(new)));
    changed(new)
        .nth(kept)
        .or_else(|| {
            let parted = old.map_or(0, |old| agreeing(lines(old), lines(new)));
            lines(new).nth(parted).or_else(|| lines(new).last())
        })
        .map(|line| (line.kind, line.no))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn diff(body: &str) -> FileDiff {
        ob_diff::parse_diff(&format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n{body}"
        ))
        .unwrap_or_default()
        .remove(0)
    }

    const BEFORE: &str = "@@ -1,2 +1,3 @@\n a\n+one\n b\n";

    #[rstest]
    #[case::first_sight(None, BEFORE, (LineKind::Added, 2))]
    #[case::a_later_hunk(
        Some(BEFORE),
        "@@ -1,2 +1,3 @@\n a\n+one\n b\n@@ -20,2 +21,3 @@\n y\n+two\n z\n",
        (LineKind::Added, 22)
    )]
    #[case::an_earlier_hunk(
        Some("@@ -20,2 +20,3 @@\n y\n+two\n z\n"),
        "@@ -1,2 +1,3 @@\n a\n+one\n b\n@@ -20,2 +21,3 @@\n y\n+two\n z\n",
        (LineKind::Added, 2)
    )]
    #[case::a_line_edited_again(Some(BEFORE), "@@ -1,2 +1,3 @@\n a\n+uno\n b\n", (LineKind::Added, 2))]
    #[case::a_removal(Some(BEFORE), "@@ -1,2 +1,2 @@\n a\n+one\n-b\n", (LineKind::Removed, 2))]
    #[case::a_change_taken_back(
        Some("@@ -1,2 +1,4 @@\n a\n+one\n+two\n b\n"),
        BEFORE,
        (LineKind::Context, 3)
    )]
    fn an_edit_is_found_by_what_the_older_diff_lacks(
        #[case] old: Option<&str>,
        #[case] new: &str,
        #[case] line: (LineKind, usize),
    ) {
        let old = old.map(diff);

        assert_eq!(edited_line(old.as_ref(), &diff(new)), Some(line));
    }
}
