//! The Finished screen: the removed workspaces, and what became of each step of the picked one. It holds the reads and the
//! selection; the renderer draws them.

use std::collections::BTreeMap;

use ob_gui_api::{Key, KeyOutcome, Modifiers, Query, StepMark};
use ob_proto::gui::{
    DiffView, Finished, FinishedDecision, FinishedFacts, FinishedLeft, FinishedRelease,
    FinishedRow, FinishedStep, FinishedSummary, ReleaseStep, StepStatus,
};

use ob_time::age::SHORT_DAYS;

use crate::cost_words;
use crate::fetch::Fetch;
use crate::finished_sections::FinishedSection;
use crate::finished_turns::{TurnAct, TurnLog};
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

pub(crate) const UNRECORDED: &str = "not recorded";

/// Where the row `row` sits among the list's children, given each row's heading: a heading precedes each new group.
#[must_use]
pub fn child_of_row<'a>(groups: impl Iterator<Item = &'a str>, row: usize) -> usize {
    let mut heads: Vec<&str> = groups.take(row.saturating_add(1)).collect();

    heads.dedup();
    row.saturating_add(heads.len())
}

/// The day heading of a row removed `days` calendar days ago.
#[must_use]
const fn age_group(days: i32) -> &'static str {
    match days {
        ..=0 => "Today",
        1..=6 => "This week",
        _ => "Earlier",
    }
}

/// The heading of a row that ended at `at`, seen at `now`; `offset` is the minutes east of UTC at an instant.
#[must_use]
pub fn day_group(at: u64, now: u64, offset: impl Fn(u64) -> i32) -> &'static str {
    let day = |ms: u64| {
        i64::try_from(ms)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(offset(ms)).saturating_mul(60_000))
            .div_euclid(86_400_000)
    };

    age_group(i32::try_from(day(now).saturating_sub(day(at))).unwrap_or(i32::MAX))
}

/// How long ago a row ended.
#[must_use]
pub fn row_age(at: u64, now: u64) -> String {
    format!("{} ago", SHORT_DAYS.unsigned_ms(now.saturating_sub(at)))
}

fn found(query: &Query, row: &FinishedRow) -> bool {
    let texts: Vec<&str> = [row.item.as_deref(), row.title.as_deref()]
        .into_iter()
        .flatten()
        .chain([row.ws.as_str(), row.ended.as_str()])
        .chain(row.repos.iter().chain(&row.summary).map(String::as_str))
        .collect();

    query.finds(&texts)
}

/// The first text a search hit that the row does not draw.
#[must_use]
pub fn found_elsewhere<'a>(query: &Query, row: &'a FinishedRow) -> Option<&'a str> {
    // the name stands in for a missing title
    let hidden_ws = row.title.is_some().then_some(row.ws.as_str());

    let drawn: Vec<&str> = [
        row.item.as_deref(),
        Some(row.title.as_deref().unwrap_or(&row.ws)),
        Some(row.ended.as_str()),
    ]
    .into_iter()
    .flatten()
    .chain(row.repos.iter().map(String::as_str))
    .collect();
    let missing = query.missing_from(&drawn);

    hidden_ws
        .into_iter()
        .chain(row.summary.iter().map(String::as_str))
        .find(|text| !missing.ranges(text).is_empty())
}

fn or_unrecorded(value: Option<String>, what: &str) -> String {
    value.unwrap_or_else(|| format!("{what} {UNRECORDED}"))
}

/// The repo and priority under a row's title.
#[must_use]
pub fn row_facts(repos: &[String], priority: Option<&str>) -> String {
    let repos = (!repos.is_empty()).then(|| repos.join(", "));
    let repos = or_unrecorded(repos, "repo");
    let priority = or_unrecorded(priority.map(str::to_owned), "priority");

    format!("{repos} · {priority}")
}

/// The CI and token totals, each by its name.
#[must_use]
pub fn total_rows(summary: &FinishedSummary) -> [(&'static str, String); 4] {
    cost_words::rows(summary.cost.as_ref())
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
        summary: row.summary.iter().map(|text| plain(text)).collect(),
        release: row.release.as_ref().map(clean_release),
    }
}

/// A tag name is the forge's text, as a step's detail is.
fn clean_release(release: &FinishedRelease) -> FinishedRelease {
    FinishedRelease {
        repo: plain(&release.repo),
        released: release.released.as_deref().map(plain),
        steps: release
            .steps
            .iter()
            .map(|step| ReleaseStep {
                detail: step.detail.as_deref().map(plain),
                ..step.clone()
            })
            .collect(),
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
        shipped: facts.shipped.as_deref().map(prose),
        decisions: facts
            .decisions
            .iter()
            .map(|one| FinishedDecision {
                what: plain(&one.what),
                who: one.who.as_deref().map(plain),
                at: one.at,
            })
            .collect(),
        left: facts
            .left
            .iter()
            .map(|one| FinishedLeft {
                id: one.id.as_deref().map(plain),
                text: one.text.as_deref().map(plain),
                url: one.url.clone(),
            })
            .collect(),
        follow_ups: facts
            .follow_ups
            .as_ref()
            .map(|ids| ids.iter().map(|id| plain(id)).collect()),
        ..facts.clone()
    }
}

fn clean_summary(summary: &FinishedSummary) -> FinishedSummary {
    FinishedSummary {
        title: summary.title.as_deref().map(plain),
        ended: plain(&summary.ended),
        facts: clean_facts(&summary.facts),
        steps: summary.steps.iter().map(clean_step).collect(),
        release: summary.release.as_ref().map(clean_release),
        ..summary.clone()
    }
}

#[derive(Debug, Default)]
pub struct FinishedPane {
    list: Slot<Finished>,
    summary: Slot<FinishedSummary>,
    all: Vec<FinishedRow>,
    /// Those of `all` the search finds.
    rows: Vec<FinishedRow>,
    query: Query,
    shown: Option<FinishedSummary>,
    selected: Option<String>,
    /// The sections opened or closed by hand; the rest keep their default.
    folds: BTreeMap<FinishedSection, bool>,
    log: TurnLog,
    diff: Slot<DiffView>,
    /// Whether the picked one's whole diff covers the screen.
    whole: bool,
}

impl FinishedPane {
    /// Returns whether to redraw. A summary of a workspace no longer picked is dropped.
    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        if *key == ViewKey::Finished {
            return self.refresh_list(fetch);
        }
        if let ViewKey::FinishedTurns(ws) | ViewKey::FinishedTurn(ws, _) = key {
            return self.selected.as_ref() == Some(ws) && self.log.refresh(fetch, key);
        }
        if let ViewKey::FinishedDiff(ws) = key {
            return self.selected.as_ref() == Some(ws) && self.diff.refresh(fetch, key);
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
            self.all = list
                .rows
                .iter()
                .filter(|row| workspace(&row.ws).is_some())
                .map(clean_row)
                .collect();
            self.filter();
        }

        changed
    }

    fn filter(&mut self) {
        self.rows = self
            .all
            .iter()
            .filter(|row| found(&self.query, row))
            .cloned()
            .collect();
        self.keep_selection();
    }

    /// Lists what `typed` finds. Returns whether that changed.
    pub fn search(&mut self, typed: &str) -> bool {
        let query = Query::new(typed);
        let changed = query != self.query;
        if changed {
            self.query = query;
            self.filter();
        }

        changed
    }

    #[must_use]
    pub const fn query(&self) -> &Query {
        &self.query
    }

    /// Whether workspaces have finished but the search finds none.
    #[must_use]
    pub const fn nothing_matches(&self) -> bool {
        self.rows.is_empty() && !self.all.is_empty()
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
            self.folds = BTreeMap::new();
            self.log = TurnLog::default();
            self.diff = Slot::new();
            self.whole = false;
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

    /// Picks a workspace before the list that names it has been read, dropping the search that could hide it.
    pub fn want(&mut self, ws: &str) {
        self.search("");
        self.pick(Some(ws.to_owned()));
    }

    /// Up and down move the selection and stop at the ends; `d` opens the whole diff.
    pub fn key(&mut self, key: &Key) -> KeyOutcome {
        if key.modifiers != Modifiers::NONE {
            return KeyOutcome::Ignored;
        }
        let delta = match key.name.as_str() {
            "j" | "down" => 1,
            "k" | "up" => -1,
            "d" => {
                self.open_whole();
                return KeyOutcome::Consumed;
            }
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

    /// The listed rows; none until the list has been read.
    #[must_use]
    pub fn rows(&self) -> Option<&[FinishedRow]> {
        self.list.model().map(|_| self.rows.as_slice())
    }

    /// The picked workspace's summary, once read.
    #[must_use]
    pub const fn summary(&self) -> Option<&FinishedSummary> {
        self.shown.as_ref()
    }

    #[must_use]
    pub fn is_open(&self, section: FinishedSection) -> bool {
        let default = || {
            self.summary()
                .is_some_and(|summary| section.opens_first(summary))
        };

        self.folds.get(&section).copied().unwrap_or_else(default)
    }

    pub fn toggle(&mut self, section: FinishedSection) {
        let open = self.is_open(section);

        self.retry_diff();
        self.folds.insert(section, !open);
    }

    #[must_use]
    pub fn all_open(&self) -> bool {
        FinishedSection::ALL
            .into_iter()
            .filter(|section| self.summary().is_none_or(|summary| section.shown(summary)))
            .all(|section| self.is_open(section))
    }

    /// Opens every section, or closes them all when they are all open.
    pub fn toggle_all(&mut self) {
        let open = !self.all_open();

        self.retry_diff();
        self.folds = FinishedSection::ALL
            .into_iter()
            .map(|section| (section, open))
            .collect();
    }

    #[must_use]
    pub const fn turns(&self) -> &TurnLog {
        &self.log
    }

    pub fn act_turn(&mut self, act: TurnAct) {
        self.log.act(act);
    }

    pub fn open_whole(&mut self) {
        self.retry_diff();
        self.whole = self.selected.is_some();
    }

    /// Asking for a diff again reads again one that failed.
    fn retry_diff(&mut self) {
        if self.diff_failed() {
            self.diff = Slot::new();
        }
    }

    /// Whether the picked one's diff read failed with nothing to show.
    #[must_use]
    pub fn diff_failed(&self) -> bool {
        self.diff.model().is_none() && self.diff.error().is_some()
    }

    pub const fn close_whole(&mut self) {
        self.whole = false;
    }

    #[must_use]
    pub const fn whole(&self) -> bool {
        self.whole
    }

    /// The diff of the picked workspace, once read.
    #[must_use]
    pub const fn diff(&self) -> Option<&DiffView> {
        self.diff.model()
    }

    /// The diff is read only once something shows it: it costs a call per pull request.
    fn wants_diff(&self) -> bool {
        self.whole || self.is_open(FinishedSection::Diff)
    }

    /// The reads this screen shows.
    #[must_use]
    pub fn view_keys(&self) -> Vec<ViewKey> {
        let picked = self.selected.iter().flat_map(|ws| {
            let diff = self.wants_diff().then(|| ViewKey::FinishedDiff(ws.clone()));

            std::iter::once(ViewKey::FinishedSummary(ws.clone()))
                .chain(self.log.keys(ws))
                .chain(diff)
        });

        std::iter::once(ViewKey::Finished).chain(picked).collect()
    }

    /// The reads the picked workspace still owes.
    #[must_use]
    pub fn unread(&self) -> Vec<ViewKey> {
        let unread = self.summary.model().is_none() && self.summary.error().is_none();
        let unread_diff =
            self.wants_diff() && self.diff.model().is_none() && self.diff.error().is_none();

        self.selected
            .iter()
            .flat_map(|ws| {
                let summary = unread.then(|| ViewKey::FinishedSummary(ws.clone()));

                let diff = unread_diff.then(|| ViewKey::FinishedDiff(ws.clone()));

                summary.into_iter().chain(self.log.unread(ws)).chain(diff)
            })
            .collect()
    }

    pub fn errors(&self) -> impl Iterator<Item = &str> {
        self.list
            .error()
            .into_iter()
            .chain(self.summary.error())
            .chain(self.diff.error())
            .chain(self.log.errors())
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
        assert_eq!((pane.rows(), pane.unread()), (None, Vec::new()));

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
            [
                ViewKey::FinishedSummary("w1".to_owned()),
                ViewKey::FinishedTurns("w1".to_owned())
            ]
        );
        assert!(pane.refresh(&Served(SUMMARY), &ViewKey::FinishedSummary("w1".to_owned())));
        assert_eq!(
            (pane.unread(), pane.summary().map(|found| found.steps.len())),
            (vec![ViewKey::FinishedTurns("w1".to_owned())], Some(17))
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

    #[rstest]
    #[case(-1, "Today")]
    #[case(0, "Today")]
    #[case(1, "This week")]
    #[case(6, "This week")]
    #[case(7, "Earlier")]
    fn rows_group_by_age(#[case] days: i32, #[case] group: &str) {
        assert_eq!(age_group(days), group);
    }

    #[test]
    fn a_failed_diff_read_is_read_again_when_asked_for_again() {
        let mut pane = listed();
        press(&mut pane, "j");
        pane.refresh(&Served(SUMMARY), &ViewKey::FinishedSummary("w1".to_owned()));
        press(&mut pane, "d");
        pane.refresh(&Served("not json"), &ViewKey::FinishedDiff("w1".to_owned()));
        let turns = ViewKey::FinishedTurns("w1".to_owned());
        assert_eq!(
            (pane.diff_failed(), pane.unread()),
            (true, vec![turns.clone()])
        );

        press(&mut pane, "d");

        assert_eq!(
            (pane.diff_failed(), pane.unread()),
            (false, vec![turns, ViewKey::FinishedDiff("w1".to_owned())])
        );
    }

    #[test]
    fn a_failed_read_after_a_good_one_keeps_the_diff_shown() {
        let mut pane = listed();
        press(&mut pane, "j");
        pane.refresh(&Served(SUMMARY), &ViewKey::FinishedSummary("w1".to_owned()));
        press(&mut pane, "d");
        let key = ViewKey::FinishedDiff("w1".to_owned());
        pane.refresh(&Served(r#"{"repos":[]}"#), &key);
        pane.refresh(&Served("not json"), &key);

        press(&mut pane, "d");

        assert_eq!((pane.diff_failed(), pane.diff().is_some()), (false, true));
    }

    #[test]
    fn folds_start_at_their_default_and_go_with_the_pick() {
        let mut pane = listed();
        press(&mut pane, "j");
        pane.refresh(&Served(SUMMARY), &ViewKey::FinishedSummary("w1".to_owned()));
        assert!(!pane.is_open(FinishedSection::Cost));

        pane.toggle(FinishedSection::Cost);
        assert!(pane.is_open(FinishedSection::Cost) && !pane.all_open());
        pane.toggle_all();
        assert!(pane.all_open());
        pane.toggle_all();
        assert!(
            FinishedSection::ALL
                .into_iter()
                .all(|section| !pane.is_open(section))
        );

        pane.toggle(FinishedSection::Steps);
        press(&mut pane, "j");
        assert!(!pane.is_open(FinishedSection::Steps));
    }

    const DAY: u64 = 86_400_000;
    /// Noon of the hundredth day after the epoch.
    const NOW: u64 = 100 * DAY + DAY / 2;

    #[rstest]
    #[case::now(NOW, 0, "Today")]
    #[case::midnight(100 * DAY, 0, "Today")]
    #[case::just_before_midnight(100 * DAY - 1, 0, "This week")]
    #[case::sixth_day(94 * DAY, 0, "This week")]
    #[case::seventh_day(94 * DAY - 1, 0, "Earlier")]
    #[case::ahead_of_the_clock(NOW + DAY, 0, "Today")]
    #[case::east_moves_midnight(100 * DAY - 1, 60, "Today")]
    #[case::west_moves_midnight(100 * DAY, -60, "This week")]
    fn a_row_groups_by_local_calendar_day(
        #[case] at: u64,
        #[case] offset: i32,
        #[case] group: &str,
    ) {
        assert_eq!(day_group(at, NOW, |_| offset), group);
    }

    #[test]
    fn a_row_says_how_long_ago_it_ended() {
        assert_eq!(row_age(NOW - 3 * 3_600_000, NOW), "3h ago");
    }

    const SEARCHED: &str = r#"{"rows":[
        {"ws":"w2","title":"Name the queue","ended":"merged","at":2,"item":"LED-207","repos":["payouts"]},
        {"ws":"w1","title":"Store attempts","ended":"ended with no PR: spike","at":1,"item":"LED-210","repos":["ledger"],"summary":["Retry counts"]}]}"#;

    #[rstest]
    #[case::empty("", &["w2", "w1"])]
    #[case::ticket("207", &["w2"])]
    #[case::title("attempts", &["w1"])]
    #[case::repo("ledger", &["w1"])]
    #[case::state("spike", &["w1"])]
    #[case::summary("retry", &["w1"])]
    #[case::fuzzy("nmqu", &["w2"])]
    #[case::every_term("store payouts", &[])]
    fn a_search_lists_what_it_finds(#[case] typed: &'static str, #[case] want: &[&str]) {
        let mut pane = FinishedPane::default();
        pane.refresh(&Served(SEARCHED), &ViewKey::Finished);

        pane.search(typed);

        let listed: Vec<&str> = pane
            .rows()
            .unwrap_or_default()
            .iter()
            .map(|row| row.ws.as_str())
            .collect();
        assert_eq!(listed, want);
        assert_eq!(pane.nothing_matches(), want.is_empty());
    }

    #[test]
    fn the_selection_and_keys_follow_the_listed_rows() {
        let mut pane = listed();

        pane.search("cache");
        assert_eq!((pane.selected(), pane.position()), (Some("w1"), Some(0)));
        press(&mut pane, "j");
        assert_eq!(pane.selected(), Some("w1"));

        pane.search("no such thing");
        assert_eq!((pane.selected(), pane.unread()), (None, Vec::new()));

        pane.search("");
        press(&mut pane, "j");
        assert_eq!(pane.selected(), Some("w1"));
    }

    #[rstest]
    #[case::one_term("retry")]
    #[case::past_a_term_the_row_draws("1 retry")]
    fn a_hit_the_row_does_not_draw_is_named(#[case] typed: &str) {
        let mut pane = FinishedPane::default();
        pane.refresh(&Served(SEARCHED), &ViewKey::Finished);
        pane.search(typed);

        let row = pane.rows().and_then(<[_]>::first);

        assert_eq!(
            row.and_then(|row| found_elsewhere(pane.query(), row)),
            Some("Retry counts")
        );
    }

    #[rstest]
    #[case(0, 1)]
    #[case(1, 2)]
    #[case(2, 4)]
    #[case(3, 6)]
    fn a_row_is_found_past_its_headings(#[case] row: usize, #[case] child: usize) {
        let groups = ["Today", "Today", "This week", "Earlier"];

        assert_eq!(child_of_row(groups.into_iter(), row), child);
    }
}
