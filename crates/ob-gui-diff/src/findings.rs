use ob_action::{FindingSeverity, HeldMark};
use ob_diff::FileDiff;

/// What a finding's card acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardId {
    Finding(u64),
    Draft(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardAct {
    Toggle,
    Comment,
    Edit,
    Discard,
}

/// What a note row shows and offers beyond its summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: CardId,
    /// Whether the finding is kept, which a comment written in its place does not change.
    pub send: bool,
    pub detail: Vec<String>,
    /// The host's cursor is on this card.
    pub selected: bool,
}

impl Card {
    #[must_use]
    pub const fn actions(&self) -> [(CardAct, &'static str); 2] {
        match (self.id, self.send) {
            (CardId::Finding(_), true) => {
                [(CardAct::Toggle, "Drop"), (CardAct::Comment, "Comment")]
            }
            (CardId::Finding(_), false) => {
                [(CardAct::Toggle, "Keep"), (CardAct::Comment, "Comment")]
            }
            (CardId::Draft(_), _) => [(CardAct::Edit, "Edit"), (CardAct::Discard, "Discard")],
        }
    }
}

/// Note indices under each file's header, and those under a line with its new-file number.
pub(crate) type Placed = (Vec<Vec<usize>>, Vec<Vec<(usize, usize)>>);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    items: Vec<HeldMark>,
    /// By item, or empty where notes are plain.
    cards: Vec<Card>,
    repos: Vec<String>,
}

impl Findings {
    /// Control characters are stripped: a reviewer wrote the text.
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
            cards: Vec::new(),
            repos: Vec::new(),
        }
    }

    /// Findings whose notes are cards, each under the line it marks.
    #[must_use]
    pub fn with_cards(found: Vec<(HeldMark, Card)>) -> Self {
        let (items, cards): (Vec<_>, Vec<_>) = found.into_iter().unzip();
        let cards = cards
            .into_iter()
            .map(|card| Card {
                detail: card
                    .detail
                    .iter()
                    .flat_map(|text| text.lines())
                    .map(|line| line.replace(char::is_control, " "))
                    .filter(|line| !line.trim().is_empty())
                    .collect(),
                ..card
            })
            .collect();
        Self {
            cards,
            ..Self::new(items)
        }
    }

    #[must_use]
    pub fn card(&self, index: usize) -> Option<&Card> {
        self.cards.get(index)
    }

    /// The rows each card takes after its summary: its detail, then its buttons.
    pub(crate) fn parts(&self) -> Vec<usize> {
        self.cards
            .iter()
            .map(|card| card.detail.len().saturating_add(1))
            .collect()
    }

    /// A card with a line to sit under leaves its file's header.
    #[must_use]
    pub(crate) fn placed(&self, notes: Vec<Vec<usize>>) -> Placed {
        if self.cards.is_empty() {
            return (notes, Vec::new());
        }
        let line = |index: usize| {
            self.get(index)
                .filter(|item| !item.stale && item.line > 0)
                .map(|item| (index, item.line))
        };
        notes
            .into_iter()
            .map(|file| {
                (
                    file.iter()
                        .copied()
                        .filter(|&at| line(at).is_none())
                        .collect(),
                    file.iter().filter_map(|&at| line(at)).collect(),
                )
            })
            .unzip()
    }

    /// A finding then marks only files of its own repo.
    #[must_use]
    pub fn in_repos(self, repos: Vec<String>) -> Self {
        Self { repos, ..self }
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&HeldMark> {
        self.items.get(index)
    }

    fn on(&self, item: &HeldMark, file: usize, path: &str) -> bool {
        item.file == path
            && (item.repo.is_empty() || self.repos.get(file).is_none_or(|repo| *repo == item.repo))
    }

    /// Per file in file order, each by line.
    #[must_use]
    pub fn notes(&self, files: &[FileDiff]) -> Vec<Vec<usize>> {
        files
            .iter()
            .enumerate()
            .map(|(file, diff)| self.sorted(|item| self.on(item, file, &diff.path)))
            .collect()
    }

    /// On no file of `files`, by file and line.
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

    /// To be sent, and toggled off.
    #[must_use]
    pub fn counts(&self, file: usize, path: &str) -> (usize, usize) {
        let mine = || self.items.iter().filter(|item| self.on(item, file, path));
        let kept = mine().filter(|item| item.keep).count();
        (kept, mine().count().saturating_sub(kept))
    }

    /// In the new file. A finding to be sent beats one toggled off, then the one that matters most. A stale finding marks no line.
    #[must_use]
    pub fn on_line(&self, file: usize, path: &str, line: usize) -> Option<&HeldMark> {
        self.items
            .iter()
            .filter(|item| !item.stale && item.line == line && self.on(item, file, path))
            .min_by_key(|item| (!item.keep, rank(item.severity)))
    }
}

const fn rank(tier: FindingSeverity) -> u8 {
    match tier {
        FindingSeverity::ChangeRequested => 0,
        FindingSeverity::Nit => 1,
        FindingSeverity::Future | FindingSeverity::Unknown => 2,
    }
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    fn mark(
        file: &str,
        line: usize,
        severity: FindingSeverity,
        keep: bool,
        summary: &str,
    ) -> HeldMark {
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
            mark(
                "a.rs",
                9,
                FindingSeverity::Nit,
                true,
                "later\u{1b}[2J\nline",
            ),
            mark("a.rs", 4, FindingSeverity::ChangeRequested, false, "off"),
            mark("a.rs", 4, FindingSeverity::Future, true, "sent"),
            mark("gone.rs", 1, FindingSeverity::Nit, true, "elsewhere"),
        ])
    }

    #[test]
    fn a_card_leaves_the_header_only_for_a_current_line() {
        let card = |id| Card {
            id: CardId::Finding(id),
            send: true,
            detail: vec!["one\n\ntwo\u{1b}".to_owned()],
            selected: false,
        };
        let found = Findings::with_cards(vec![
            (mark("a.rs", 4, FindingSeverity::Nit, true, "here"), card(1)),
            (mark("a.rs", 0, FindingSeverity::Nit, true, "file"), card(2)),
        ]);

        assert_eq!(
            (
                found.placed(vec![vec![0, 1]]),
                found.card(0).map(|card| card.detail.clone())
            ),
            (
                (vec![vec![1]], vec![vec![(0, 4)]]),
                Some(vec!["one".to_owned(), "two ".to_owned()])
            )
        );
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
            severity: FindingSeverity::Nit,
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
