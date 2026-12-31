//! A proposal's text as the file the diff pane draws. No window types.

use std::collections::BTreeSet;

use ob_diff::{FileDiff, LineKind, parse_diff};
use ob_gui_diff_gpui::HunkId;

/// The header lines the diff pane draws or that say nothing about the change. Any other is shown as text.
const HEADERS: [&str; 11] = [
    "diff --git ",
    "--- ",
    "+++ ",
    "index ",
    "new file mode ",
    "deleted file mode ",
    "old mode ",
    "new mode ",
    "similarity index ",
    "rename from ",
    "rename to ",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProposalFiles {
    pub(crate) files: Vec<FileDiff>,
    /// The line numbers are the file's own.
    pub(crate) numbered: bool,
}

/// Text that does not read as one whole diff is drawn line by line, so nothing of it is left out.
pub(crate) fn files(name: &str, text: &str) -> ProposalFiles {
    let name: String = name
        .chars()
        .map(|char| if char.is_control() { '\u{fffd}' } else { char })
        .collect();
    let read = |body: &str| {
        let headed = format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n{body}");
        parse_diff(&headed).unwrap_or_default()
    };
    let parsed = if text.starts_with("diff --git ") {
        parse_diff(text).unwrap_or_default()
    } else {
        read(text)
    };
    if whole(&parsed, text) {
        return ProposalFiles {
            files: parsed,
            numbered: true,
        };
    }

    ProposalFiles {
        files: read(&as_hunk(text)),
        numbered: false,
    }
}

/// Whether the parsed file holds every line of `text`.
fn whole(parsed: &[FileDiff], text: &str) -> bool {
    let [file] = parsed else {
        return false;
    };
    let lines: Vec<&str> = text.trim_end_matches('\n').lines().collect();
    let Some(start) = lines.iter().position(|line| line.starts_with("@@")) else {
        return false;
    };
    let (head, body) = lines.split_at(start);
    let known = head.iter().all(|line| {
        HEADERS.iter().any(|header| line.starts_with(header)) || line.trim().is_empty()
    });
    let hunks = body.iter().filter(|line| line.starts_with("@@")).count();
    let written = body
        .iter()
        .filter(|line| !line.starts_with("@@") && !line.starts_with('\\'))
        .count();
    let read: usize = file.hunks.iter().map(|hunk| hunk.lines.len()).sum();

    known && !file.binary && (hunks, written) == (file.hunks.len(), read)
}

fn as_hunk(text: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            if line.starts_with(['+', '-', ' ']) {
                line.to_owned()
            } else {
                format!(" {line}")
            }
        })
        .collect();
    let without = |sign: char| lines.iter().filter(|line| !line.starts_with(sign)).count();

    format!(
        "@@ -1,{} +1,{} @@\n{}\n",
        without('+'),
        without('-'),
        lines.join("\n")
    )
}

/// The lines to have been on screen before the change is approved: a whole file's changed ones, else all of them,
/// since a hunk's unchanged lines say where its changes land.
pub(crate) fn needed(files: &[FileDiff], whole_file: bool) -> BTreeSet<(HunkId, usize)> {
    let lines = |wanted: fn(LineKind) -> bool| {
        files
            .iter()
            .enumerate()
            .flat_map(|(file, diff)| {
                diff.hunks
                    .iter()
                    .enumerate()
                    .map(move |(hunk, held)| (HunkId { file, hunk }, held))
            })
            .flat_map(move |(id, held)| {
                held.lines
                    .iter()
                    .enumerate()
                    .filter(move |(_, line)| wanted(line.kind))
                    .map(move |(at, _)| (id, at))
            })
            .collect::<BTreeSet<_>>()
    };
    let changed = whole_file
        .then(|| lines(|kind| kind != LineKind::Context))
        .filter(|changed| !changed.is_empty());

    changed.unwrap_or_else(|| lines(|_| true))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    type Case<'a> = (&'a str, bool, &'a [(LineKind, &'a str, usize)]);

    #[test]
    fn every_line_of_a_proposal_is_drawn() {
        use LineKind::{Added, Context, Removed};

        let cases: [Case<'_>; 5] = [
            (
                "--- a/A.md\n+++ b/A.md\n@@ -4 +4,2 @@\n x\n+y\n",
                true,
                &[(Context, "x", 4), (Added, "y", 5)],
            ),
            (
                "@@ -4 +4 @@\n-x\n+y\n",
                true,
                &[(Removed, "x", 4), (Added, "y", 4)],
            ),
            (
                "-x\n+y\nz",
                false,
                &[(Removed, "x", 1), (Added, "y", 1), (Context, "z", 2)],
            ),
            (
                "@@ -1 +1 @@\n-x\n+y\n+hidden\n",
                false,
                &[
                    (Context, "@@ -1 +1 @@", 1),
                    (Removed, "x", 2),
                    (Added, "y", 2),
                    (Added, "hidden", 3),
                ],
            ),
            (
                "Beware\n@@ -1 +1 @@\n-x\n+y\n",
                false,
                &[
                    (Context, "Beware", 1),
                    (Context, "@@ -1 +1 @@", 2),
                    (Removed, "x", 3),
                    (Added, "y", 3),
                ],
            ),
        ];

        for (text, numbered, expected) in cases {
            let read = files("A.md", text);
            let lines: Vec<_> = read
                .files
                .iter()
                .flat_map(|file| &file.hunks)
                .flat_map(|hunk| &hunk.lines)
                .map(|line| (line.kind, line.text.as_str(), line.no))
                .collect();

            assert_eq!(
                (read.numbered, lines.as_slice()),
                (numbered, expected),
                "{text}"
            );
        }
    }

    #[test]
    fn an_approval_needs_a_whole_files_changed_lines_and_every_line_of_hunks() {
        let rows = |text: &str, whole_file: bool| -> Vec<usize> {
            needed(&files("A.md", text).files, whole_file)
                .into_iter()
                .map(|(_, at)| at)
                .collect()
        };

        let diff = "@@ -1,2 +1,2 @@\n a\n-b\n+c\n";
        assert_eq!(rows(diff, true), [1, 2]);
        assert_eq!(rows(diff, false), [0, 1, 2]);
        assert_eq!(rows("a\nb", true), [0, 1]);
    }
}
