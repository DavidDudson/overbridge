//! Full diff mode: every change of a repo's `git diff`, drawn from `ob-diff`'s rows, for the viewer and
//! `overbridge diff --full`.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use ob_config::Approvals;
use ob_diff::{
    AnalyzedFile, FocusOptions, Languages, Noise, changes, count_changed_lines, full_rows,
    parse_diff,
};
use ob_turn::diffcache::focused_diff_args;
use serde_json::Value;

use crate::diff_git::DiffGit;
use crate::viewer::rows::{inline_rows, pair_rows};
use crate::viewer::term::{BOLD, DIM, RESET, sgr_only};

/// The most a full-mode render may take.
const RENDER_LIMIT: Duration = Duration::from_secs(60);

/// Git's own default, for a render told no context.
const CONTEXT: u32 = 3;

/// Below this many columns the two cells and the divider of a split row cannot all show.
pub(crate) const MIN_SPLIT_WIDTH: usize = 5;

/// What a full-mode render is told: the width and layout, the files and what to leave out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Render<'a> {
    pub(crate) columns: usize,
    pub(crate) side_by_side: bool,
    pub(crate) paths: &'a [String],
    /// Lines of context round a change; git's own when none.
    pub(crate) context: Option<u32>,
    pub(crate) ignore_comments: bool,
    /// Name each file above its rows.
    pub(crate) headers: bool,
    pub(crate) languages: Languages,
}

/// What a diff compares: `base` against `target`, or against the worktree when there is none, in `dir`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) dir: &'a Path,
    pub(crate) base: &'a str,
    pub(crate) target: Option<&'a str>,
}

/// Git's own coloured diff, for when the diff cannot be read any other way.
pub(crate) fn plain_git(git: &dyn DiffGit, at: &Place<'_>) -> String {
    let mut args: Vec<String> = ["diff", "--no-ext-diff", "--color=always", at.base]
        .map(str::to_owned)
        .to_vec();

    args.extend(at.target.map(str::to_owned));

    git.raw(at.dir, &args, RENDER_LIMIT).unwrap_or_default()
}

fn header(file: &AnalyzedFile) -> String {
    let (added, removed) = count_changed_lines(changes(file));
    let from = if file.path == file.old_path {
        String::new()
    } else {
        format!("{} \u{2192} ", file.old_path)
    };

    format!(
        "{BOLD}\u{2500}\u{2500} {from}{}{RESET}{DIM} ({}) +{added} \u{2212}{removed}{RESET}",
        file.path,
        file.status.as_str()
    )
}

/// The diff's files with nothing hidden, comment edits excepted when `ignore_comments`; none when it cannot be read.
fn read(raw: &str, ignore_comments: bool, languages: Languages) -> Option<Vec<AnalyzedFile>> {
    let mut keep = HashSet::from(Noise::ALL);

    if ignore_comments {
        keep.remove(&Noise::Comments);
    }
    let options = FocusOptions {
        keep,
        languages,
        ..FocusOptions::default()
    };

    parse_diff(raw)
        .ok()
        .and_then(|parsed| ob_diff::analyze(&parsed, &options).ok())
}

fn draw(file: &AnalyzedFile, render: &Render<'_>) -> Vec<String> {
    let rows = full_rows(file).unwrap_or_default();
    let mut lines = if render.headers {
        vec![header(file)]
    } else {
        Vec::new()
    };

    lines.extend(
        if render.side_by_side && render.columns >= MIN_SPLIT_WIDTH {
            pair_rows(&rows, render.columns)
        } else {
            inline_rows(&rows, render.columns)
        },
    );

    lines
}

/// One repo's diff of `base` against `target` (the worktree when none) in the full mode; empty when nothing changed.
pub(crate) fn render_repo(git: &dyn DiffGit, at: &Place<'_>, render: &Render<'_>) -> String {
    let mut args = focused_diff_args(render.context.unwrap_or(CONTEXT), at.base, at.target);

    args.insert(3, "--ignore-space-at-eol".to_owned());
    // a path is a path: `app/[id]` must not match `app/i` too
    args.extend(render.paths.iter().map(|path| format!(":(literal){path}")));
    let raw = git.raw(at.dir, &args, RENDER_LIMIT).unwrap_or_default();
    // a diff that cannot be read is shown as git wrote it, never as no changes
    let Some(files) = read(&raw, render.ignore_comments, render.languages) else {
        return sgr_only(&raw);
    };
    let lines: Vec<String> = files.iter().flat_map(|file| draw(file, render)).collect();

    sgr_only(&lines.join("\n"))
}

/// Whether a comment proposal is waiting for the user: the review shows comments, so the diff must too.
fn proposing_comments(meta: &Path, ws: &str) -> bool {
    let Some(Value::Object(batch)) =
        std::fs::read_to_string(meta.join("propose").join(format!("{ws}.json")))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return false;
    };

    batch.get("v") == Some(&Value::from(1))
        && batch
            .get("proposals")
            .and_then(Value::as_array)
            .is_some_and(|list| {
                list.iter().any(|proposal| {
                    proposal.get("kind").and_then(Value::as_str) == Some("comments")
                        && matches!(
                            proposal.get("status").and_then(Value::as_str),
                            Some("pending" | "changed")
                        )
                })
            })
}

/// Whether the full diffs leave comment-only changes out: when comments need approval, unless one is up for review.
pub(crate) fn ignores_comments(meta: &Path, ws: &str) -> bool {
    Approvals::read_marker(meta, ws).is_some_and(|set| set.needs("comments"))
        && !proposing_comments(meta, ws)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const LANGUAGES: Languages = Languages::new(&[
        ob_provider_rust::DIFF,
        ob_provider_typescript::DIFF,
        ob_provider_languages::DIFF,
    ]);

    use ob_diff::SideRow;

    use super::*;
    use crate::viewer::rows::UNCUT;

    const DIFF: &str = "diff --git a/a.js b/a.js\n--- a/a.js\n+++ b/a.js\n@@ -1,4 +1,4 @@\n-// old\n+// new\n keep();\n-  go();\n-a(1);\n+    go();\n+a(2);\n";

    struct Fake;

    impl DiffGit for Fake {
        fn trimmed(&self, _dir: &Path, _args: &[&str]) -> Option<String> {
            None
        }

        fn raw(&self, _dir: &Path, _args: &[String], _limit: Duration) -> Option<String> {
            Some(DIFF.to_owned())
        }

        fn tree(&self, _dir: &Path) -> Option<String> {
            None
        }
    }

    /// `text` without its colour codes.
    fn plain(text: &str) -> String {
        let mut parts = text.split('\u{1b}');
        let head = parts.next().unwrap_or_default().to_owned();

        parts.fold(head, |out, part| {
            out + part.split_once('m').map_or("", |(_, rest)| rest)
        })
    }

    #[rstest]
    #[case::everything(
        false,
        "@@ -1,4 +1,4 @@\n-// old\n+// new\n keep();\n-  go();\n-a(1);\n+    go();\n+a(2);"
    )]
    #[case::comments_noted(
        true,
        "@@ -1,4 +1,4 @@\n\u{22ef} comments +1 \u{2212}1\n keep();\n-  go();\n-a(1);\n+    go();\n+a(2);"
    )]
    fn the_full_diff_shows_every_change(#[case] ignore_comments: bool, #[case] want: &str) {
        let at = Place {
            dir: Path::new("."),
            base: "main",
            target: None,
        };
        let render = Render {
            columns: UNCUT,
            side_by_side: false,
            paths: &[],
            context: None,
            ignore_comments,
            headers: false,
            languages: LANGUAGES,
        };

        assert_eq!(plain(&render_repo(&Fake, &at, &render)), want);
    }

    #[rstest]
    #[case::mode_newline_and_tab(
        "diff --git a/x b/x\nold mode 100644\nnew mode 100755\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-\tfoo\n-end\n\\ No newline at end of file\n+  foo\n+end\n",
        "old mode 100644\nnew mode 100755\nno newline at end of old file\n@@ -1,2 +1,2 @@\n-\u{2192} foo\n-end\n+  foo\n+end"
    )]
    #[case::new_symlink(
        "diff --git a/l b/l\nnew file mode 120000\n--- /dev/null\n+++ b/l\n@@ -0,0 +1 @@\n+target\n\\ No newline at end of file\n",
        "new file mode 120000\nno newline at end of new file\n@@ -0,0 +1 @@\n+target"
    )]
    fn the_full_diff_says_what_its_lines_cannot(#[case] diff: &str, #[case] want: &str) {
        let render = Render {
            columns: UNCUT,
            side_by_side: false,
            paths: &[],
            context: None,
            ignore_comments: false,
            headers: false,
            languages: LANGUAGES,
        };
        let lines: Vec<String> = read(diff, false, LANGUAGES)
            .unwrap_or_default()
            .iter()
            .flat_map(|file| draw(file, &render))
            .collect();

        assert_eq!(plain(&lines.join("\n")), want);
    }

    #[test]
    fn a_binary_file_still_says_its_mode_changed() {
        let diff = "diff --git a/x b/x\nold mode 100644\nnew mode 100755\nindex 111..222\nBinary files a/x and b/x differ\n";
        let rows: Vec<_> = read(diff, false, LANGUAGES)
            .unwrap_or_default()
            .iter()
            .flat_map(|file| full_rows(file).unwrap_or_default())
            .collect();

        assert_eq!(
            rows,
            [
                SideRow::Note("old mode 100644".to_owned()),
                SideRow::Note("new mode 100755".to_owned()),
                SideRow::Note("binary file differs".to_owned())
            ]
        );
    }
}
