use std::collections::{BTreeMap, BTreeSet};

use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::pr_diff::{parts_of, path_of};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Change<'diff> {
    line: &'diff str,
    ends_file: bool,
}

#[derive(Clone, Copy)]
enum Fate {
    Keep,
    Invert,
    Context,
    Hide,
}

struct FileDiff<'diff> {
    header: &'diff str,
    hunks: Vec<&'diff str>,
}

impl<'diff> FileDiff<'diff> {
    fn changes(&self) -> Vec<Change<'diff>> {
        self.hunks
            .iter()
            .flat_map(|hunk| {
                let mut lines = hunk.lines().skip(1).peekable();
                std::iter::from_fn(move || {
                    let line = lines.next()?;
                    let ends_file = lines.peek().is_some_and(|next| next.starts_with('\\'));
                    Some(Change { line, ends_file })
                })
                .filter(|change| change.line.starts_with(['+', '-']))
            })
            .collect()
    }

    fn status(&self) -> impl Iterator<Item = &'diff str> {
        self.header
            .lines()
            .filter(|line| !line.starts_with("index "))
    }

    fn blob(&self) -> Option<&'diff str> {
        let index = self
            .header
            .lines()
            .find_map(|line| line.strip_prefix("index "))?;
        let (_, new) = index.split_once("..")?;
        new.split(' ').next()
    }
}

fn files(diff: &str) -> Vec<(&str, FileDiff<'_>)> {
    parts_of(diff, "diff --git ")
        .into_iter()
        .filter_map(|file| {
            let path = path_of(file.lines().next()?)?;
            let parts = parts_of(file, "@@");
            let (header, hunks) = parts.split_first()?;
            let hunks = hunks.to_vec();
            Some((path, FileDiff { header, hunks }))
        })
        .collect()
}

fn new_start(header: &str) -> Option<(usize, &str)> {
    let (_, rest) = header.split_once(" +")?;
    let (range, tail) = rest.split_once(" @@")?;
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    let start: usize = start.parse().ok()?;
    Some((start.saturating_add(usize::from(count == "0")), tail))
}

struct Edit<'diff> {
    before: Vec<Change<'diff>>,
    fate: Fate,
}

#[derive(Default)]
struct Body {
    text: String,
    old: usize,
    new: usize,
    changed: bool,
}

impl Body {
    fn push(&mut self, sign: char, content: &str, ends_file: bool) {
        self.old = self.old.saturating_add(usize::from(sign != '+'));
        self.new = self.new.saturating_add(usize::from(sign != '-'));
        self.changed |= sign != ' ';
        self.text.push(sign);
        self.text.push_str(content);
        self.text.push('\n');
        if ends_file {
            self.text.push_str("\\ No newline at end of file\n");
        }
    }

    fn change(&mut self, change: Change<'_>, fate: Fate) {
        let Some((sign, content)) = change.line.split_at_checked(1) else {
            return;
        };
        let added = sign == "+";
        let sign = match fate {
            Fate::Keep => Some(if added { '+' } else { '-' }),
            Fate::Invert => Some(if added { '-' } else { '+' }),
            Fate::Context => added.then_some(' '),
            Fate::Hide => None,
        };
        if let Some(sign) = sign {
            self.push(sign, content, change.ends_file);
        }
    }
}

fn rewrite<'diff>(
    hunks: &[&str],
    edits: impl IntoIterator<Item = Edit<'diff>>,
) -> Vec<(usize, String)> {
    let mut edits = edits.into_iter();
    hunks
        .iter()
        .filter_map(|hunk| {
            let mut lines = hunk.lines();
            let (start, tail) = new_start(lines.next()?)?;
            let mut body = Body::default();
            let mut lines = lines.peekable();
            while let Some(line) = lines.next() {
                let ends_file = lines.peek().is_some_and(|next| next.starts_with('\\'));
                if line.starts_with(['+', '-']) {
                    let edit = edits.next()?;
                    edit.before
                        .into_iter()
                        .for_each(|dropped| body.change(dropped, Fate::Invert));
                    body.change(Change { line, ends_file }, edit.fate);
                } else if let Some(content) = line.strip_prefix(' ') {
                    body.push(' ', content, ends_file);
                }
            }
            let Body {
                text,
                old,
                new,
                changed,
            } = body;
            changed.then(|| {
                (
                    start,
                    format!("@@ -{start},{old} +{start},{new} @@{tail}\n{text}"),
                )
            })
        })
        .collect()
}

fn between(path_header: &str, approved: &FileDiff<'_>, now: &FileDiff<'_>) -> Option<String> {
    let (old, new) = (approved.changes(), now.changes());
    let mut seen = BTreeSet::new();
    let mut gone = BTreeSet::new();
    let mut matched = BTreeSet::new();
    let mut replaced = BTreeMap::new();
    for op in capture_diff_slices(Algorithm::Myers, &old, &new) {
        match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                matched.extend(old_index..old_index.saturating_add(len));
                seen.extend(new_index..new_index.saturating_add(len));
            }
            DiffOp::Delete {
                old_index, old_len, ..
            } => gone.extend(old_index..old_index.saturating_add(old_len)),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                ..
            } => {
                let lines = old.iter().skip(old_index).take(old_len).copied();
                replaced.insert(new_index, lines.collect::<Vec<_>>());
            }
            DiffOp::Insert { .. } => {}
        }
    }
    let now_edits = (0..new.len()).map(|at| Edit {
        before: replaced.remove(&at).unwrap_or_default(),
        fate: if seen.contains(&at) {
            Fate::Context
        } else {
            Fate::Keep
        },
    });
    let approved_edits = (0..old.len()).map(|at| Edit {
        before: Vec::new(),
        fate: if gone.contains(&at) {
            Fate::Invert
        } else if matched.contains(&at) {
            Fate::Context
        } else {
            Fate::Hide
        },
    });
    let mut hunks = rewrite(&now.hunks, now_edits);
    if !gone.is_empty() {
        hunks.extend(rewrite(&approved.hunks, approved_edits));
    }
    hunks.sort_by_key(|(start, _)| *start);

    let same_status = approved.status().eq(now.status());
    let hunkless = approved.hunks.is_empty() && now.hunks.is_empty();
    let header = match (same_status, hunkless) {
        (true, true) if approved.blob() == now.blob() => return None,
        (true, false) if hunks.is_empty() => return None,
        (true, false) => format!("{path_header}\n"),
        _ => now.header.to_owned(),
    };
    Some(
        std::iter::once(header)
            .chain(hunks.into_iter().map(|(_, hunk)| hunk))
            .collect(),
    )
}

fn undone_status(line: &str) -> Option<String> {
    let swaps = [
        ("diff --git ", "diff --git "),
        ("new file mode ", "deleted file mode "),
        ("deleted file mode ", "new file mode "),
        ("old mode ", "new mode "),
        ("new mode ", "old mode "),
        ("rename from ", "rename to "),
        ("rename to ", "rename from "),
        ("Binary files ", "Binary files "),
    ];
    swaps.iter().find_map(|(from, to)| {
        let rest = line.strip_prefix(from)?;
        Some(format!("{to}{rest}\n"))
    })
}

fn undone(approved: &FileDiff<'_>) -> String {
    let edits = approved.changes().into_iter().map(|_| Edit {
        before: Vec::new(),
        fate: Fate::Invert,
    });
    approved
        .status()
        .filter_map(undone_status)
        .chain(
            rewrite(&approved.hunks, edits)
                .into_iter()
                .map(|(_, hunk)| hunk),
        )
        .collect()
}

pub(crate) fn interdiff(approved: &str, now: &str) -> String {
    let approved = files(approved);
    let now = files(now);
    let mut left: BTreeMap<&str, &FileDiff<'_>> =
        approved.iter().map(|(path, file)| (*path, file)).collect();
    let kept: String = now
        .iter()
        .filter_map(|(path, file)| match left.remove(path) {
            Some(before) => between(file.header.lines().next()?, before, file),
            None => Some(
                std::iter::once(file.header)
                    .chain(file.hunks.iter().copied())
                    .collect(),
            ),
        })
        .collect();
    let dropped = approved
        .iter()
        .filter(|(path, _)| left.contains_key(path))
        .map(|(_, file)| undone(file));
    std::iter::once(kept).chain(dropped).collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::approved_lines_at_new_offsets(
        "diff --git a/x b/x\nindex 1..2 100644\n@@ -1 +1,2 @@\n keep\n+one\n",
        "diff --git a/x b/x\nindex 3..4 100644\n@@ -9 +9,2 @@\n other\n+one\n",
        ""
    )]
    #[case::an_edited_line(
        "diff --git a/x b/x\n@@ -1 +1,3 @@\n keep\n+one\n+two\n",
        "diff --git a/x b/x\n@@ -5 +5,3 @@ fn f\n keep\n+one\n+2\n",
        "diff --git a/x b/x\n@@ -5,3 +5,3 @@ fn f\n keep\n one\n-two\n+2\n"
    )]
    #[case::a_second_copy_of_an_approved_line(
        "diff --git a/x b/x\n@@ -1,0 +2 @@\n+}\n",
        "diff --git a/x b/x\n@@ -1,0 +2 @@\n+}\n@@ -7,0 +9 @@\n+}\n",
        "diff --git a/x b/x\n@@ -9,0 +9,1 @@\n+}\n"
    )]
    #[case::a_restored_removal(
        "diff --git a/x b/x\n@@ -1,2 +1 @@\n keep\n-old\n@@ -8 +7 @@\n-a\n+b\n",
        "diff --git a/x b/x\n@@ -8 +8 @@\n-a\n+b\n",
        "diff --git a/x b/x\n@@ -1,1 +1,2 @@\n keep\n+old\n"
    )]
    #[case::a_dropped_new_file(
        "diff --git a/n b/n\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/n\n@@ -0,0 +1 @@\n+n\n\\ No newline at end of file\n",
        "",
        "diff --git a/n b/n\ndeleted file mode 100644\n@@ -1,1 +1,0 @@\n-n\n\\ No newline at end of file\n"
    )]
    #[case::the_same_binary(
        "diff --git a/b b/b\nindex 1..2 100644\nBinary files a/b and b/b differ\n",
        "diff --git a/b b/b\nindex 9..2 100644\nBinary files a/b and b/b differ\n",
        ""
    )]
    #[case::a_changed_binary(
        "diff --git a/b b/b\nindex 1..2 100644\nBinary files a/b and b/b differ\n",
        "diff --git a/b b/b\nindex 1..3 100644\nBinary files a/b and b/b differ\n",
        "diff --git a/b b/b\nindex 1..3 100644\nBinary files a/b and b/b differ\n"
    )]
    fn only_what_differs_from_the_approval(
        #[case] approved: &str,
        #[case] now: &str,
        #[case] want: &str,
    ) {
        assert_eq!(interdiff(approved, now), want);
    }
}
