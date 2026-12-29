//! The Finished screen: the removed workspaces, and what became of each step of the picked one. It holds the reads and the
//! selection; the renderer draws them.

use ob_gui_api::{Key, KeyOutcome, Modifiers, StepMark};
use ob_proto::gui::{
    Finished, FinishedFacts, FinishedRow, FinishedStep, FinishedSummary, StepStatus,
};

use crate::fetch::Fetch;
use crate::key::{ViewKey, is_hidden, plain, workspace};
use crate::slot::Slot;

/// Where a link of a summary may be opened. Anything else is never opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkTarget<'a> {
    Web(&'a str),
    /// An absolute path.
    File(&'a str),
}

#[must_use]
pub fn link_target(target: &str) -> Option<LinkTarget<'_>> {
    if target.chars().any(is_hidden) {
        return None;
    }
    if target.starts_with('/') {
        return Some(LinkTarget::File(target));
    }
    let (scheme, _) = target.split_once("://")?;

    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        .then_some(LinkTarget::Web(target))
}

/// A step's mark and word; one with no state was not recorded.
#[must_use]
pub const fn step_state(state: Option<StepStatus>) -> (StepMark, &'static str) {
    match state {
        None => (StepMark::Pending, "not recorded"),
        Some(StepStatus::Pending | StepStatus::Unknown) => (StepMark::Pending, "pending"),
        Some(StepStatus::Running) => (StepMark::Running, "running"),
        Some(StepStatus::Done) => (StepMark::Done, "done"),
        Some(StepStatus::Failed) => (StepMark::Failed, "failed"),
        Some(StepStatus::Skipped) => (StepMark::Skipped, "skipped"),
        Some(StepStatus::NotNeeded) => (StepMark::Skipped, "not needed"),
    }
}

/// Markdown keeps its lines.
fn prose(text: &str) -> String {
    text.chars()
        .filter(|ch| matches!(ch, '\n' | '\t') || !is_hidden(*ch))
        .collect()
}

fn clean_row(row: &FinishedRow) -> FinishedRow {
    FinishedRow {
        ws: row.ws.clone(),
        title: row.title.as_deref().map(plain),
        ended: plain(&row.ended),
        at: row.at,
        repos: row.repos.iter().map(|repo| plain(repo)).collect(),
        item: row.item.as_deref().map(plain),
        priority: row.priority.as_deref().map(plain),
    }
}

fn clean_step(step: &FinishedStep) -> FinishedStep {
    FinishedStep {
        label: plain(&step.label),
        reason: step.reason.as_deref().map(plain),
        body: prose(&step.body),
        links: step
            .links
            .iter()
            .map(|link| ob_proto::gui::FinishedLink {
                label: plain(&link.label),
                target: link.target.clone(),
            })
            .collect(),
        checks: step
            .checks
            .iter()
            .map(|check| ob_proto::gui::FinishedCheck {
                layer: check.layer.as_deref().map(plain),
                command: plain(&check.command),
                passed: check.passed,
                detail: plain(&check.detail),
            })
            .collect(),
        ..step.clone()
    }
}

fn clean_facts(facts: &FinishedFacts) -> FinishedFacts {
    let text = |value: &Option<String>| value.as_deref().map(plain);

    FinishedFacts {
        repos: facts.repos.iter().map(|repo| plain(repo)).collect(),
        item: text(&facts.item),
        priority: text(&facts.priority),
        pr_title: text(&facts.pr_title),
        pr_url: facts.pr_url.clone(),
        pr_state: text(&facts.pr_state),
        by: text(&facts.by),
        ..facts.clone()
    }
}

fn clean_summary(summary: &FinishedSummary) -> FinishedSummary {
    FinishedSummary {
        title: summary.title.as_deref().map(plain),
        ended: plain(&summary.ended),
        facts: clean_facts(&summary.facts),
        steps: summary.steps.iter().map(clean_step).collect(),
        ..summary.clone()
    }
}

#[derive(Debug, Default)]
pub struct FinishedPane {
    list: Slot<Finished>,
    summary: Slot<FinishedSummary>,
    rows: Vec<FinishedRow>,
    shown: Option<FinishedSummary>,
    selected: Option<String>,
}

impl FinishedPane {
    /// Returns whether to redraw. A summary of a workspace no longer picked is dropped.
    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        if *key == ViewKey::Finished {
            return self.refresh_list(fetch);
        }
        let picked =
            matches!(key, ViewKey::FinishedSummary(ws) if self.selected.as_ref() == Some(ws));
        let changed = picked && self.summary.refresh(fetch, key);
        if changed {
            self.shown = self.summary.model().map(clean_summary);
        }

        changed
    }

    fn refresh_list(&mut self, fetch: &dyn Fetch) -> bool {
        let changed = self.list.refresh(fetch, &ViewKey::Finished);
        if changed && let Some(list) = self.list.model() {
            self.rows = list
                .rows
                .iter()
                .filter(|row| workspace(&row.ws).is_some())
                .map(clean_row)
                .collect();
            self.keep_selection();
        }

        changed
    }

    fn keep_selection(&mut self) {
        if self.position().is_none() {
            let first = self.rows.first().map(|row| row.ws.clone());
            self.pick(first);
        }
    }

    fn pick(&mut self, ws: Option<String>) {
        if self.selected != ws {
            self.selected = ws;
            self.summary = Slot::new();
            self.shown = None;
        }
    }

    /// Returns whether the selection moved.
    pub fn select(&mut self, ws: &str) -> bool {
        let moves =
            self.selected.as_deref() != Some(ws) && self.rows.iter().any(|row| row.ws == ws);
        if moves {
            self.pick(Some(ws.to_owned()));
        }

        moves
    }

    /// Picks a workspace before the list that names it has been read.
    pub fn want(&mut self, ws: &str) {
        self.pick(Some(ws.to_owned()));
    }

    /// Up and down move the selection and stop at the ends.
    pub fn key(&mut self, key: &Key) -> KeyOutcome {
        if key.modifiers != Modifiers::NONE {
            return KeyOutcome::Ignored;
        }
        let delta = match key.name.as_str() {
            "j" | "down" => 1,
            "k" | "up" => -1,
            _other => return KeyOutcome::Ignored,
        };
        if let Some(at) = self.position() {
            let to = crate::lines::step(at, delta, self.rows.len());
            let next = self.rows.get(to).map(|row| row.ws.clone());
            self.pick(next);
        }

        KeyOutcome::Consumed
    }

    /// The picked row's place in the list.
    #[must_use]
    pub fn position(&self) -> Option<usize> {
        let selected = self.selected.as_deref()?;

        self.rows.iter().position(|row| row.ws == selected)
    }

    #[must_use]
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// None until the list has been read.
    #[must_use]
    pub fn rows(&self) -> Option<&[FinishedRow]> {
        self.list.model().map(|_| self.rows.as_slice())
    }

    /// The picked workspace's summary, once read.
    #[must_use]
    pub const fn summary(&self) -> Option<&FinishedSummary> {
        self.shown.as_ref()
    }

    /// The reads this screen shows.
    #[must_use]
    pub fn view_keys(&self) -> Vec<ViewKey> {
        std::iter::once(ViewKey::Finished)
            .chain(self.selected.clone().map(ViewKey::FinishedSummary))
            .collect()
    }

    /// The summary read a newly picked workspace still owes.
    #[must_use]
    pub fn unread(&self) -> Option<ViewKey> {
        let unread = self.summary.model().is_none() && self.summary.error().is_none();

        self.selected
            .clone()
            .filter(|_| unread)
            .map(ViewKey::FinishedSummary)
    }

    pub fn errors(&self) -> impl Iterator<Item = &str> {
        self.list.error().into_iter().chain(self.summary.error())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::fetch::FetchError;

    const LIST: &str = include_str!("../../../proto/fixtures/gui/gui-finished.full.json");
    const SUMMARY: &str =
        include_str!("../../../proto/fixtures/gui/gui-finished-summary.full.json");

    struct Served(&'static str);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.to_owned())
        }
    }

    fn press(pane: &mut FinishedPane, name: &str) -> KeyOutcome {
        pane.key(&Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        })
    }

    fn listed() -> FinishedPane {
        let mut pane = FinishedPane::default();
        pane.refresh(&Served(LIST), &ViewKey::Finished);
        pane
    }

    #[test]
    fn it_is_loading_until_read_and_an_empty_list_picks_nothing() {
        let mut pane = FinishedPane::default();
        assert_eq!((pane.rows(), pane.unread()), (None, None));

        pane.refresh(&Served(r#"{"rows":[]}"#), &ViewKey::Finished);

        assert_eq!(pane.rows().map(<[_]>::len), Some(0));
        assert_eq!(pane.view_keys(), [ViewKey::Finished]);
    }

    #[test]
    fn the_first_row_is_picked_and_a_read_keeps_the_workspace_picked() {
        let mut pane = listed();
        assert_eq!(pane.selected(), Some("w2"));
        press(&mut pane, "j");

        pane.refresh(
            &Served(r#"{"rows":[{"ws":"w9","ended":"merged","at":3},{"ws":"w1","ended":"merged","at":1}]}"#),
            &ViewKey::Finished,
        );
        assert_eq!((pane.selected(), pane.position()), (Some("w1"), Some(1)));

        pane.refresh(
            &Served(r#"{"rows":[{"ws":"w9","ended":"merged","at":3}]}"#),
            &ViewKey::Finished,
        );
        assert_eq!(pane.selected(), Some("w9"));
    }

    #[test]
    fn keys_stop_at_the_ends_and_a_move_drops_the_old_summary() {
        let mut pane = listed();
        press(&mut pane, "k");
        press(&mut pane, "down");
        assert_eq!(
            pane.unread(),
            Some(ViewKey::FinishedSummary("w1".to_owned()))
        );
        assert!(pane.refresh(&Served(SUMMARY), &ViewKey::FinishedSummary("w1".to_owned())));
        assert_eq!(
            (pane.unread(), pane.summary().map(|found| found.steps.len())),
            (None, Some(17))
        );
        assert!(!pane.refresh(&Served(SUMMARY), &ViewKey::FinishedSummary("w2".to_owned())));

        press(&mut pane, "j");
        press(&mut pane, "j");

        assert_eq!((pane.selected(), pane.summary()), (Some("w3"), None));
        assert_eq!(press(&mut pane, "x"), KeyOutcome::Ignored);
    }

    #[rstest]
    #[case::web(
        "https://example.com/a",
        Some(LinkTarget::Web("https://example.com/a"))
    )]
    #[case::upper("HTTP://example.com", Some(LinkTarget::Web("HTTP://example.com")))]
    #[case::path("/meta/a.png", Some(LinkTarget::File("/meta/a.png")))]
    #[case::file_url("file:///etc/passwd", None)]
    #[case::scheme("vscode://open?x=1", None)]
    #[case::script("javascript:alert(1)", None)]
    #[case::relative("docs/a.md", None)]
    #[case::control("/meta/a\n.png", None)]
    fn only_a_web_address_or_an_absolute_path_opens(
        #[case] target: &str,
        #[case] want: Option<LinkTarget<'_>>,
    ) {
        assert_eq!(link_target(target), want);
    }

    #[test]
    fn a_step_with_no_state_reads_not_recorded() {
        assert_eq!(step_state(None).1, "not recorded");
        assert_eq!(step_state(Some(StepStatus::NotNeeded)).1, "not needed");
    }
}
