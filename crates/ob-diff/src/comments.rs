use crate::error::DiffError;
use crate::types::{AnalyzedFile, AnalyzedHunk, FocusOptions, Noise, Part};
use crate::{analyze, parse_diff};

/// `line` without its colour codes (`ESC [ … m`).
fn plain(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut rest = line;

    while let Some((before, code)) = rest.split_once("\x1b[") {
        text.push_str(before);
        rest = code.split_once('m').map_or("", |(_, after)| after);
    }
    text.push_str(rest);

    text
}

/// Whether every change in `hunk` is a comment edit.
fn comments_only(hunk: &AnalyzedHunk) -> bool {
    let mut noise = hunk.parts.iter().filter_map(|part| match part {
        Part::Change(change) => Some(change.noise),
        Part::Context(_) => None,
    });

    noise.next() == Some(Some(Noise::Comments)) && noise.all(|kind| kind == Some(Noise::Comments))
}

/// `patch` (coloured or not) without its comment-only hunks, and the paths of the files that lost one.
///
/// A file that then has nothing to show goes too (a rename or a mode change stays). Every other line comes back as it was.
///
/// # Errors
///
/// Returns [`DiffError::Pattern`] when a built-in pattern fails to compile.
pub fn without_comment_hunks(patch: &str) -> Result<(String, Vec<String>), DiffError> {
    let text: String = patch.split_inclusive('\n').map(plain).collect();
    let files = analyze(&parse_diff(&text)?, &FocusOptions::default())?;
    let mut files = files.iter();
    let mut file: Option<&AnalyzedFile> = None;
    let mut hunks: std::slice::Iter<'_, AnalyzedHunk> = [].iter();
    let (mut header, mut body) = (String::new(), String::new());
    let mut kept = String::with_capacity(patch.len());
    let (mut in_header, mut keep) = (true, true);
    let mut hidden: Vec<String> = Vec::new();

    for line in patch.split_inclusive('\n') {
        let bare = plain(line);

        if bare.starts_with("diff --git ") {
            push_file(&mut kept, file, &header, &body);
            header.clear();
            body.clear();
            file = files.next();
            hunks = file.map_or(&[][..], |file| &file.hunks).iter();
            (in_header, keep) = (true, true);
            header.push_str(line);
        } else if bare.starts_with("@@") {
            in_header = false;
            keep = !hunks.next().is_some_and(comments_only);

            if keep {
                body.push_str(line);
            } else if let Some(file) = file
                && hidden.last() != Some(&file.path)
            {
                hidden.push(file.path.clone());
            }
        } else if in_header {
            header.push_str(line);
        } else if keep {
            body.push_str(line);
        }
    }
    push_file(&mut kept, file, &header, &body);

    Ok((kept, hidden))
}

/// Adds one file's lines to `kept`, unless its every hunk was dropped and its header alone says nothing.
fn push_file(kept: &mut String, file: Option<&AnalyzedFile>, header: &str, body: &str) {
    let emptied = body.is_empty()
        && file.is_some_and(|file| {
            !file.hunks.is_empty() && !file.mode_change && file.path == file.old_path
        });

    if !emptied {
        kept.push_str(header);
        kept.push_str(body);
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::without_comment_hunks;

    const HEAD: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n";
    const COMMENT: &str = "@@ -1,2 +1,2 @@\n-// old\n+// new\n let a = 1;\n";
    const CODE: &str = "@@ -9 +9 @@\n-let b = 1;\n+let b = 2;\n";

    #[rstest]
    #[case::comment_hunk_goes(&[HEAD, COMMENT, CODE], &[HEAD, CODE], &["a.rs"])]
    #[case::emptied_file_goes(&[HEAD, COMMENT], &[], &["a.rs"])]
    #[case::code_stays(&[HEAD, CODE], &[HEAD, CODE], &[])]
    #[case::coloured(
        &[HEAD, "\x1b[36m@@ -1 +1 @@\x1b[m\n\x1b[31m-// old\x1b[m\n\x1b[32m+\x1b[m\x1b[32m// new\x1b[m\n", CODE],
        &[HEAD, CODE],
        &["a.rs"]
    )]
    fn drops_hunks_that_only_edit_comments(
        #[case] patch: &[&str],
        #[case] want: &[&str],
        #[case] hidden: &[&str],
    ) {
        assert_eq!(
            without_comment_hunks(&patch.concat()).expect("patterns"),
            (
                want.concat(),
                hidden.iter().map(|path| (*path).to_owned()).collect()
            )
        );
    }
}
