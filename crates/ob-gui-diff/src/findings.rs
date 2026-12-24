//! The review findings held for a diff: which file and line each sits on, and how many a file has.

use ob_action::{HeldMark, Tier};
use ob_diff::FileDiff;

/// The held findings of a diff.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    items: Vec<HeldMark>,
    /// The repo of each file of the diff, in file order.
    repos: Vec<String>,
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
                    file: clean(&item.file),
                    summary: clean(&item.summary),
                    ..item
                })
                .collect(),
            repos: Vec::new(),
        }
    }

    /// Says which repo each file of the diff is from, so a finding marks only the files of its own.
    #[must_use]
    pub fn in_repos(self, repos: Vec<String>) -> Self {
        Self { repos, ..self }
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&HeldMark> {
        self.items.get(index)
    }

    /// Whether `item` is on the file numbered `file`, at `path`.
    fn on(&self, item: &HeldMark, file: usize, path: &str) -> bool {
        item.file == path
            && (item.repo.is_empty() || self.repos.get(file).is_none_or(|repo| *repo == item.repo))
    }

    /// The findings of each file of `files`, in file order, each by line.
    #[must_use]
    pub fn notes(&self, files: &[FileDiff]) -> Vec<Vec<usize>> {
        files
            .iter()
            .enumerate()
            .map(|(file, diff)| self.sorted(|item| self.on(item, file, &diff.path)))
            .collect()
    }

    /// The findings on no file of `files`, by file and line.
    #[must_use]
    pub fn loose(&self, files: &[FileDiff]) -> Vec<usize> {
        self.sorted(|item| {
            !files
                .iter()
                .enumerate()
                .any(|(file, diff)| self.on(item, file, &diff.path))
        })
    }

    fn sorted(&self, wanted: impl Fn(&HeldMark) -> bool) -> Vec<usize> {
        let mut found: Vec<(&str, usize, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| wanted(item))
            .map(|(index, item)| (item.file.as_str(), item.line, index))
            .collect();
        found.sort_unstable();
        found.into_iter().map(|(_, _, index)| index).collect()
    }

    /// How many findings of the file will be sent, and how many were toggled off.
    #[must_use]
    pub fn counts(&self, file: usize, path: &str) -> (usize, usize) {
        let mine = || self.items.iter().filter(|item| self.on(item, file, path));
        let kept = mine().filter(|item| item.keep).count();
        (kept, mine().count().saturating_sub(kept))
    }

    /// The finding that marks line `line` of the new file: one that will be sent before one toggled off, then the one
    /// that matters most. A stale finding marks no line.
    #[must_use]
    pub fn on_line(&self, file: usize, path: &str, line: usize) -> Option<&HeldMark> {
        self.items
            .iter()
            .filter(|item| !item.stale && item.line == line && self.on(item, file, path))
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
            repo: String::new(),
            stale: false,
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
                findings.counts(0, "a.rs"),
                findings.counts(1, "b.rs"),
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
                .on_line(0, "a.rs", line)
                .map(|item| item.summary.as_str())
        };
        assert_eq!(
            (on(4), on(9), on(5)),
            (Some("sent"), Some("later [2J line"), None)
        );
    }

    #[test]
    fn a_finding_on_no_file_of_the_diff_is_loose_and_a_stale_one_marks_no_line() {
        let files =
            parse_diff("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-x\n+y\n")
                .unwrap_or_default();
        let held = |repo: &str, stale| HeldMark {
            repo: repo.to_owned(),
            file: "a.rs".to_owned(),
            line: 1,
            severity: Tier::Nit,
            keep: true,
            stale,
            summary: String::new(),
        };
        let findings = Findings::new(vec![held("app", true), held("lib", false)])
            .in_repos(vec!["app".to_owned()]);

        assert_eq!(
            (
                findings.notes(&files),
                findings.loose(&files),
                findings.on_line(0, "a.rs", 1)
            ),
            (vec![vec![0]], vec![1], None)
        );
    }
}
