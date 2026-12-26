//! A proposed change shown in its file: every line of the file, with the change in place.

/// Where a hunk says it starts, and its rows, each led by ' ', '+' or '-'.
struct Hunk {
    old: usize,
    new: usize,
    old_len: usize,
    new_len: usize,
    rows: Vec<String>,
}

#[derive(Clone, Copy)]
enum Side {
    Old,
    New,
}

impl Side {
    const fn absent(self) -> char {
        match self {
            Self::Old => '+',
            Self::New => '-',
        }
    }

    const fn start(self, hunk: &Hunk) -> usize {
        match self {
            Self::Old => hunk.old,
            Self::New => hunk.new,
        }
    }

    fn lines(self, hunk: &Hunk) -> Vec<&str> {
        hunk.rows
            .iter()
            .filter(|row| !row.starts_with(self.absent()))
            .filter_map(|row| row.get(1..))
            .collect()
    }
}

/// Where each hunk's side sits in the file.
struct Placed {
    side: Side,
    at: Vec<usize>,
    /// Lines matched: the longer match is the more telling one.
    matched: usize,
    /// How far the hunks sit from where they say they start.
    drift: usize,
}

/// `diff` as one hunk over all of `text`, the file as it is now, whether or not the change is already in it.
/// `applied` settles a change that reads either way. The error says why there is no such view.
pub(crate) fn whole(
    file: &str,
    text: &str,
    diff: &str,
    applied: bool,
) -> Result<String, &'static str> {
    let hunks = hunks(diff)?;
    let lines: Vec<&str> = text.lines().collect();
    let old = place(&lines, &hunks, Side::Old);
    let new = place(&lines, &hunks, Side::New);
    let placed = match (old, new) {
        (Some(old), Some(new)) => {
            let rank = |placed: &Placed| (placed.matched, usize::MAX.saturating_sub(placed.drift));
            match rank(&new).cmp(&rank(&old)) {
                std::cmp::Ordering::Greater => new,
                std::cmp::Ordering::Equal if applied => new,
                std::cmp::Ordering::Less | std::cmp::Ordering::Equal => old,
            }
        }
        (Some(only), None) | (None, Some(only)) => only,
        (None, None) => return Err("the change no longer applies to the file"),
    };

    Ok(joined(file, &lines, &hunks, &placed))
}

fn hunks(diff: &str) -> Result<Vec<Hunk>, &'static str> {
    let mut out: Vec<Hunk> = Vec::new();
    let mut lines = diff.lines().peekable();

    while let Some(line) = lines.next() {
        if let Some(((old, old_len), (new, new_len))) = ranges(line) {
            out.push(Hunk {
                old,
                new,
                old_len,
                new_len,
                rows: Vec::new(),
            });
            continue;
        }
        let second_file = line.starts_with("diff --git")
            || (line.starts_with("--- ")
                && lines.peek().is_some_and(|next| next.starts_with("+++ ")));
        let Some(hunk) = out.last_mut() else {
            continue;
        };
        if second_file {
            return Err("the diff changes more than one file");
        }
        match line.chars().next() {
            Some(' ' | '+' | '-') => hunk.rows.push(line.to_owned()),
            None => hunk.rows.push(" ".to_owned()),
            Some(_) => {}
        }
    }
    if let Some(last) = out.last_mut() {
        while last.rows.last().is_some_and(|row| row == " ")
            && Side::Old.lines(last).len() > last.old_len
            && Side::New.lines(last).len() > last.new_len
        {
            last.rows.pop();
        }
    }

    (!out.is_empty())
        .then_some(out)
        .ok_or("the diff has no hunks")
}

fn ranges(header: &str) -> Option<((usize, usize), (usize, usize))> {
    let mut words = header.strip_prefix("@@ ")?.split_whitespace();
    let mut range = |sign: char| {
        let range = words.next()?.strip_prefix(sign)?;
        let (start, len) = range.split_once(',').unwrap_or((range, "1"));
        Some((start.parse::<usize>().ok()?, len.parse::<usize>().ok()?))
    };

    Some((range('-')?, range('+')?))
}

/// Each side in order, each at its match nearest to where it says it starts.
fn place(lines: &[&str], hunks: &[Hunk], side: Side) -> Option<Placed> {
    let mut from = 0_usize;
    let mut placed = Placed {
        side,
        at: Vec::with_capacity(hunks.len()),
        matched: 0,
        drift: 0,
    };

    for hunk in hunks {
        let wanted = side.lines(hunk);
        let creates = matches!(side, Side::Old) && hunk.old == 0 && hunk.old_len == 0;
        if creates && !lines.is_empty() {
            return None;
        }
        let start = side.start(hunk);
        // a side with no lines names the line it follows
        let said = if wanted.is_empty() {
            start
        } else {
            start.saturating_sub(1)
        };
        let at = if wanted.is_empty() {
            said.min(lines.len()).max(from)
        } else {
            (from..=lines.len().checked_sub(wanted.len())?)
                .filter(|at| {
                    lines
                        .get(*at..)
                        .is_some_and(|rest| rest.starts_with(&wanted))
                })
                .min_by_key(|at| at.abs_diff(said))?
        };
        from = at.saturating_add(wanted.len());
        placed.at.push(at);
        placed.matched = placed.matched.saturating_add(wanted.len());
        placed.drift = placed.drift.saturating_add(at.abs_diff(said));
    }

    Some(placed)
}

fn joined(file: &str, lines: &[&str], hunks: &[Hunk], placed: &Placed) -> String {
    let context = |from: usize, to: usize| {
        lines
            .get(from..to)
            .unwrap_or_default()
            .iter()
            .map(|line| format!(" {line}"))
    };
    let mut rows: Vec<String> = Vec::with_capacity(lines.len());
    let mut done = 0_usize;

    for (hunk, at) in hunks.iter().zip(&placed.at) {
        rows.extend(context(done, *at));
        rows.extend(hunk.rows.iter().cloned());
        done = at.saturating_add(placed.side.lines(hunk).len());
    }
    rows.extend(context(done, lines.len()));

    let count = |side: Side| {
        rows.iter()
            .filter(|row| !row.starts_with(side.absent()))
            .count()
    };
    let (old, new) = (count(Side::Old), count(Side::New));
    let first = |count: usize| usize::from(count > 0);

    format!(
        "--- a/{file}\n+++ b/{file}\n@@ -{},{old} +{},{new} @@\n{}\n",
        first(old),
        first(new),
        rows.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const EDIT: &str = "--- a/a.rs\n+++ b/a.rs\n@@ -2,3 +2,3 @@\n b\n-c\n+C\n d\n";
    const APPEND: &str = "@@ -2 +2,2 @@\n b\n+c\n";
    const CUT: &str = "@@ -1,2 +1 @@\n a\n-b\n";
    const TWO: &str = "@@ -1 +1 @@\n-a\n+A\n@@ -4 +4 @@\n-d\n+D\n";

    #[rstest]
    #[case::not_yet_applied(EDIT, "a\nb\nc\nd\ne\n", "@@ -1,5 +1,5 @@\n a\n b\n-c\n+C\n d\n e")]
    #[case::already_applied(EDIT, "a\nb\nC\nd\ne\n", "@@ -1,5 +1,5 @@\n a\n b\n-c\n+C\n d\n e")]
    #[case::moved_down(EDIT, "x\ny\nb\nc\nd\n", "@@ -1,5 +1,5 @@\n x\n y\n b\n-c\n+C\n d")]
    #[case::append(APPEND, "a\nb\n", "@@ -1,2 +1,3 @@\n a\n b\n+c")]
    #[case::append_applied(APPEND, "a\nb\nc\n", "@@ -1,2 +1,3 @@\n a\n b\n+c")]
    #[case::cut(CUT, "a\nb\n", "@@ -1,2 +1,1 @@\n a\n-b")]
    #[case::cut_applied(CUT, "a\n", "@@ -1,2 +1,1 @@\n a\n-b")]
    #[case::two_hunks(TWO, "a\nb\nc\nd\n", "@@ -1,4 +1,4 @@\n-a\n+A\n b\n c\n-d\n+D")]
    #[case::a_new_file("@@ -0,0 +1 @@\n+a\n", "", "@@ -0,0 +1,1 @@\n+a")]
    #[case::blank_context_keeps_its_side(
        "@@ -2 +2,2 @@\n+x\n \n",
        "a\n\nb\n",
        "@@ -1,3 +1,4 @@\n a\n+x\n \n b"
    )]
    fn the_change_sits_once_in_the_whole_file(
        #[case] diff: &str,
        #[case] text: &str,
        #[case] expected: &str,
    ) {
        assert_eq!(
            whole("a.rs", text, diff, false),
            Ok(format!("--- a/a.rs\n+++ b/a.rs\n{expected}\n"))
        );
    }

    #[rstest]
    #[case::gone(EDIT, "a\nb\nz\nd\n", "the change no longer applies to the file")]
    #[case::new_over_old(
        "@@ -0,0 +1 @@\n+a\n",
        "z\n",
        "the change no longer applies to the file"
    )]
    #[case::no_hunk("+a\n", "a\n", "the diff has no hunks")]
    #[case::two_files(
        "@@ -1 +1 @@\n-a\n+b\n--- a/z\n+++ b/z\n@@ -1 +1 @@\n-a\n+b\n",
        "a\n",
        "the diff changes more than one file"
    )]
    fn a_change_that_does_not_fit_says_why(
        #[case] diff: &str,
        #[case] text: &str,
        #[case] why: &str,
    ) {
        assert_eq!(whole("a.rs", text, diff, false), Err(why));
    }
}
