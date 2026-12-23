//! The review findings held for a diff: which file and line each sits on, and how many a file has.

use ob_action::{HeldMark, Tier};
use ob_diff::FileDiff;

/// The held findings of a diff.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    items: Vec<HeldMark>,
}

impl Findings {
    /// The findings with control characters taken out of their text, which a reviewer wrote.
    #[must_use]
    pub fn new(items: Vec<HeldMark>) -> Self {
        let clean = |text: &str| text.replace(char::is_control, " ");
        Self {
            items: items
                .into_iter()
                .map(|item| HeldMark {
                    summary: clean(&item.summary),
                    ..item
                })
                .collect(),
        }
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&HeldMark> {
        self.items.get(index)
    }

    /// The findings of each file of `files`, in file order, each by line.
    #[must_use]
    pub fn notes(&self, files: &[FileDiff]) -> Vec<Vec<usize>> {
        files
            .iter()
            .map(|file| {
                let mut mine: Vec<(usize, usize)> = self
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item.file == file.path)
                    .map(|(index, item)| (item.line, index))
                    .collect();
                mine.sort_unstable();
                mine.into_iter().map(|(_, index)| index).collect()
            })
            .collect()
    }

    /// How many findings of the file at `path` will be sent, and how many were toggled off.
    #[must_use]
    pub fn counts(&self, path: &str) -> (usize, usize) {
        let mine = || self.items.iter().filter(|item| item.file == path);
        let kept = mine().filter(|item| item.keep).count();
        (kept, mine().count().saturating_sub(kept))
    }

    /// The finding that marks line `line` of the new file at `path`: one that will be sent before one toggled off,
    /// then the one that matters most.
    #[must_use]
    pub fn on_line(&self, path: &str, line: usize) -> Option<&HeldMark> {
        self.items
            .iter()
            .filter(|item| item.line == line && item.file == path)
            .min_by_key(|item| (!item.keep, rank(item.severity)))
    }
}

const fn rank(tier: Tier) -> u8 {
    match tier {
        Tier::ChangeRequested => 0,
        Tier::Nit => 1,
        Tier::Future => 2,
    }
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    fn mark(file: &str, line: usize, severity: Tier, keep: bool, summary: &str) -> HeldMark {
        HeldMark {
            file: file.to_owned(),
            line,
            severity,
            keep,
            summary: summary.to_owned(),
        }
    }

    fn findings() -> Findings {
        Findings::new(vec![
            mark("a.rs", 9, Tier::Nit, true, "later\u{1b}[2J\nline"),
            mark("a.rs", 4, Tier::ChangeRequested, false, "off"),
            mark("a.rs", 4, Tier::Future, true, "sent"),
            mark("gone.rs", 1, Tier::Nit, true, "elsewhere"),
        ])
    }

    #[test]
    fn a_file_counts_its_sent_and_toggled_off_findings_and_lists_them_by_line() {
        let files =
            parse_diff("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-x\n+y\n")
                .unwrap_or_default();
        let findings = findings();
        assert_eq!(
            (
                findings.counts("a.rs"),
                findings.counts("b.rs"),
                findings.notes(&files)
            ),
            ((2, 1), (0, 0), vec![vec![1, 2, 0]])
        );
    }

    #[test]
    fn a_line_takes_the_sent_finding_over_a_graver_one_toggled_off() {
        let findings = findings();
        let on = |line| {
            findings
                .on_line("a.rs", line)
                .map(|item| item.summary.as_str())
        };
        assert_eq!(
            (on(4), on(9), on(5)),
            (Some("sent"), Some("later [2J line"), None)
        );
    }
}
