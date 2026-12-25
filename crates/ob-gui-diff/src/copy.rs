//! The text a selection copies: the diff lines with their `+`, `-` and space prefixes, a hunk header as it is and a
//! file as `--- path`.

use ob_diff::{DiffLine, FileDiff, LineKind};
use ob_diffview::{Row, line_of};

fn push_line(out: &mut String, files: &[FileDiff], row: &Row, index: Option<usize>) {
    let (Row::Pair { id, .. }
    | Row::Context { id, .. }
    | Row::Removed { id, .. }
    | Row::Added { id, .. }) = row
    else {
        return;
    };
    let Some(DiffLine { kind, text, .. }) = index.and_then(|line| line_of(files, *id, line)) else {
        return;
    };
    out.push(match kind {
        LineKind::Context => ' ',
        LineKind::Removed => '-',
        LineKind::Added => '+',
    });
    out.push_str(text);
    out.push('\n');
}

/// The rows as the lines of a unified diff: a file as `--- path`, a hunk as its header, a split pair as its
/// removed line then its added one.
#[must_use]
pub(crate) fn rows_text(files: &[FileDiff], rows: &[Row]) -> String {
    let mut out = String::new();
    for row in rows {
        match row {
            Row::Note { .. } | Row::Loose { .. } | Row::Hidden { .. } | Row::Gap { .. } => {}
            Row::File { file } => {
                if let Some(diff) = files.get(*file) {
                    out.push_str("--- ");
                    out.push_str(&diff.path);
                    out.push('\n');
                }
            }
            Row::Hunk { id, .. } => {
                if let Some(hunk) = files.get(id.file).and_then(|diff| diff.hunks.get(id.hunk)) {
                    out.push_str(&hunk.header);
                    out.push('\n');
                }
            }
            Row::Context { line, .. } | Row::Removed { line, .. } | Row::Added { line, .. } => {
                push_line(&mut out, files, row, Some(*line));
            }
            Row::Pair { removed, added, .. } => {
                push_line(&mut out, files, row, *removed);
                push_line(&mut out, files, row, *added);
            }
        }
    }
    out
}
