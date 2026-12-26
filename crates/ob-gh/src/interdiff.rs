use std::collections::{BTreeMap, BTreeSet};

use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::pr_diff::{parts_of, path_of};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Change<'diff> {
    line: &'diff str,
    ends_file: bool,
}

#[derive(Default)]
struct Around<'diff> {
    before: Vec<&'diff str>,
    after: Vec<&'diff str>,
}

impl Around<'_> {
    fn same_place(&self, other: &Self) -> bool {
        let same = |mine: &[&str], theirs: &[&str]| {
            mine.is_empty() == theirs.is_empty()
                && mine.iter().zip(theirs).all(|(left, right)| left == right)
        };
        same(&self.before, &other.before) || same(&self.after, &other.after)
    }
}

fn context<'diff>(lines: impl Iterator<Item = &'diff str>) -> Vec<&'diff str> {
    lines.map_while(|line| line.strip_prefix(' ')).collect()
}

fn is_change(line: &str) -> bool {
    line.starts_with(['+', '-'])
}

fn around_at<'diff>(lines: &[&'diff str], at: usize) -> Around<'diff> {
    let (head, tail) = lines.split_at(at);
    Around {
        before: context(
            head.iter()
                .rev()
                .copied()
                .skip_while(|line| is_change(line)),
        ),
        after: context(tail.iter().copied().skip_while(|line| is_change(line))),
    }
}

fn around(hunk: &str) -> Vec<Around<'_>> {
    let lines: Vec<&str> = hunk
        .lines()
        .skip(1)
        .filter(|line| !line.starts_with('\\'))
        .collect();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| is_change(line))
        .map(|(at, _)| around_at(&lines, at))
        .collect()
}

#[derive(Default)]
struct Base<'diff> {
    lines: BTreeMap<&'diff str, BTreeMap<&'diff str, usize>>,
    renames: BTreeMap<&'diff str, &'diff str>,
}

impl<'diff> Base<'diff> {
    fn read(moved: &'diff str) -> Self {
        files(moved)
            .into_iter()
            .fold(Self::default(), |mut base, (path, file)| {
                if let Some(from) = file.renamed_from() {
                    base.renames.insert(from, path);
                }
                let lines = file.changes().into_iter().fold(
                    BTreeMap::new(),
                    |mut counts: BTreeMap<_, usize>, change| {
                        let count = counts.entry(change.line).or_default();
                        *count = count.saturating_add(1);
                        counts
                    },
                );
                base.lines.insert(path, lines);
                base
            })
    }

    fn absorbed(
        &self,
        path: &str,
        changes: &[Change<'_>],
        matched: &BTreeSet<usize>,
    ) -> BTreeSet<usize> {
        let mut left = self.lines.get(path).cloned().unwrap_or_default();
        changes
            .iter()
            .enumerate()
            .filter(|(at, _)| !matched.contains(at))
            .filter_map(|(at, change)| {
                let count = left.get_mut(change.line)?;
                *count = count.checked_sub(1)?;
                Some(at)
            })
            .collect()
    }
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

    fn around(&self) -> Vec<Around<'diff>> {
        self.hunks.iter().flat_map(|hunk| around(hunk)).collect()
    }

    fn renamed_from(&self) -> Option<&'diff str> {
        self.header
            .lines()
            .find_map(|line| line.strip_prefix("rename from "))
    }

    fn status(&self) -> impl Iterator<Item = &'diff str> {
        self.header
            .lines()
            .filter(|line| !line.starts_with("index "))
    }

    fn modes(&self) -> impl Iterator<Item = &'diff str> {
        self.status().filter(|line| {
            !["diff --git ", "--- ", "+++ "]
                .iter()
                .any(|path| line.starts_with(path))
        })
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

struct Pairing {
    matched: BTreeSet<usize>,
    seen: BTreeSet<usize>,
    replaced: BTreeMap<usize, Vec<usize>>,
}

fn pair(approved: &FileDiff<'_>, now: &FileDiff<'_>) -> Pairing {
    let (old, new) = (approved.changes(), now.changes());
    let (old_around, new_around) = (approved.around(), now.around());
    let ops = capture_diff_slices(Algorithm::Myers, &old, &new);
    let (matched, seen) = ops
        .iter()
        .filter(|op| matches!(op, DiffOp::Equal { .. }))
        .flat_map(|op| op.old_range().zip(op.new_range()))
        .filter(|&(was, is)| {
            old_around
                .get(was)
                .zip(new_around.get(is))
                .is_some_and(|(was, is)| was.same_place(is))
        })
        .unzip();
    let replaced = ops
        .iter()
        .filter(|op| matches!(op, DiffOp::Replace { .. }))
        .map(|op| (op.new_range().start, op.old_range().collect()))
        .collect();
    Pairing {
        matched,
        seen,
        replaced,
    }
}

fn between(
    path: &str,
    approved: &FileDiff<'_>,
    now: &FileDiff<'_>,
    base: &Base<'_>,
) -> Option<String> {
    let (old, new) = (approved.changes(), now.changes());
    let Pairing {
        matched,
        seen,
        mut replaced,
    } = pair(approved, now);
    let absorbed = base.absorbed(path, &old, &matched);
    let inline: BTreeSet<usize> = replaced.values().flatten().copied().collect();
    let gone: BTreeSet<usize> = (0..old.len())
        .filter(|at| !matched.contains(at) && !absorbed.contains(at) && !inline.contains(at))
        .collect();
    let now_edits = (0..new.len()).map(|at| Edit {
        before: replaced
            .remove(&at)
            .into_iter()
            .flatten()
            .filter(|was| !matched.contains(was) && !absorbed.contains(was))
            .filter_map(|was| old.get(was).copied())
            .collect(),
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
        } else if matched.contains(&at) || absorbed.contains(&at) {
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

    let same_status = approved.modes().eq(now.modes());
    let hunkless = approved.hunks.is_empty() && now.hunks.is_empty();
    let header = match (same_status, hunkless) {
        (true, true) if approved.blob() == now.blob() => return None,
        (true, false) if hunks.is_empty() => return None,
        (true, false) => format!("{}\n", now.header.lines().next()?),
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

fn undone(path: &str, approved: &FileDiff<'_>, base: &Base<'_>) -> Option<String> {
    let changes = approved.changes();
    let absorbed = base.absorbed(path, &changes, &BTreeSet::new());
    let edits = (0..changes.len()).map(|at| Edit {
        before: Vec::new(),
        fate: if absorbed.contains(&at) {
            Fate::Context
        } else {
            Fate::Invert
        },
    });
    let hunks = rewrite(&approved.hunks, edits);
    if hunks.is_empty() && !changes.is_empty() {
        return None;
    }
    Some(
        approved
            .status()
            .filter_map(undone_status)
            .chain(hunks.into_iter().map(|(_, hunk)| hunk))
            .collect(),
    )
}

pub(crate) fn interdiff(approved: &str, now: &str, moved_base: &str) -> String {
    let base = Base::read(moved_base);
    let approved: BTreeMap<&str, FileDiff<'_>> = files(approved)
        .into_iter()
        .map(|(path, file)| (base.renames.get(path).copied().unwrap_or(path), file))
        .collect();
    let now = files(now);
    let renamed: BTreeMap<&str, &str> = approved
        .iter()
        .filter_map(|(path, file)| Some((file.renamed_from()?, *path)))
        .collect();
    let paired: Vec<_> = now
        .iter()
        .map(|(path, file)| {
            let was = [Some(*path), file.renamed_from(), renamed.get(path).copied()]
                .into_iter()
                .flatten()
                .find(|was| approved.contains_key(was));
            (*path, was, file)
        })
        .collect();
    let used: BTreeSet<&str> = paired.iter().filter_map(|(_, was, _)| *was).collect();
    let verbatim = |file: &FileDiff<'_>| -> String {
        std::iter::once(file.header)
            .chain(file.hunks.iter().copied())
            .collect()
    };
    let kept = paired.iter().filter_map(|(path, was, file)| {
        was.and_then(|was| approved.get(was)).map_or_else(
            || Some(verbatim(file)),
            |before| between(path, before, file, &base),
        )
    });
    let dropped = approved
        .iter()
        .filter(|(path, _)| !used.contains(*path))
        .filter_map(|(path, file)| undone(path, file, &base));
    kept.chain(dropped).collect()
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
        assert_eq!(interdiff(approved, now, ""), want);
    }

    #[rstest]
    #[case::a_line_moved_within_the_file(
        "diff --git a/x b/x\n@@ -1,2 +1,3 @@\n fn f() {\n+check();\n }\n",
        "diff --git a/x b/x\n@@ -5,2 +5,3 @@\n fn g() {\n+check();\n } // g\n",
        "",
        "diff --git a/x b/x\n@@ -1,3 +1,2 @@\n fn f() {\n-check();\n }\n@@ -5,2 +5,3 @@\n fn g() {\n+check();\n } // g\n"
    )]
    #[case::the_base_absorbed_an_approved_line(
        "diff --git a/x b/x\n@@ -1 +1,3 @@\n keep\n+one\n+two\n",
        "diff --git a/x b/x\n@@ -1,2 +1,3 @@\n keep\n one\n+two\n",
        "diff --git a/x b/x\n@@ -1 +1,2 @@\n keep\n+one\n",
        ""
    )]
    #[case::the_base_absorbed_a_whole_file(
        "diff --git a/n b/n\nnew file mode 100644\n@@ -0,0 +1 @@\n+n\n",
        "",
        "diff --git a/n b/n\nnew file mode 100644\n@@ -0,0 +1 @@\n+n\n",
        ""
    )]
    #[case::the_base_renamed_the_file(
        "diff --git a/a b/a\n@@ -1 +1,2 @@\n keep\n+one\n",
        "diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1,2 @@\n keep\n+one\n",
        "diff --git a/a b/b\nsimilarity index 100%\nrename from a\nrename to b\n",
        ""
    )]
    fn a_rewrite_is_judged_by_place_and_by_what_the_base_took(
        #[case] approved: &str,
        #[case] now: &str,
        #[case] moved_base: &str,
        #[case] want: &str,
    ) {
        assert_eq!(interdiff(approved, now, moved_base), want);
    }
}
