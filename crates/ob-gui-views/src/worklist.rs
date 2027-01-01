//! The server's ranked worklist, filtered and re-sorted.
//!
//! Every sort but `Sort::Ranked` is stable, keeping rank order among equals. Rows borrow the model, so nothing is copied per redraw.

use std::collections::BTreeSet;

use ob_proto::gui::{WorkRow, WorkStatus, Worklist};
use ob_worklist::{matches_row, row_priority};

use crate::work_people::{self, Who};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ready {
    /// To do and not blocked.
    Yes,
    Wip,
    /// Blocked, done or not yet known.
    No,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Ranked,
    /// By epic title, no epic last.
    Epic,
    /// p0 first, none last.
    Priority,
    /// By item id, `ENG-999` before `ENG-1000`.
    Item,
}

impl Sort {
    /// The sort key cycles: epic only when some ticket has one, and after the last back to server order.
    #[must_use]
    pub const fn next(self, has_epic: bool) -> Self {
        match self {
            Self::Ranked if has_epic => Self::Epic,
            Self::Ranked | Self::Epic => Self::Priority,
            Self::Priority => Self::Item,
            Self::Item => Self::Ranked,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub sort: Sort,
    /// Words that must all appear (any case) in a ticket's id, title, labels or epic.
    pub filter: String,
    /// The repo the list is narrowed to.
    pub project: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Chip {
    HighAndUp,
    NeedsYou,
    CanStart,
    Blocked,
    Mine,
    Reapprove,
    Unresolved,
    NoOwner,
}

impl Chip {
    pub const ALL: [Self; 8] = [
        Self::HighAndUp,
        Self::NeedsYou,
        Self::CanStart,
        Self::Blocked,
        Self::Mine,
        Self::Reapprove,
        Self::Unresolved,
        Self::NoOwner,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::HighAndUp => "High and up",
            Self::CanStart => "Can start",
            Self::Blocked => "Blocked",
            Self::NeedsYou => "Needs you",
            Self::Mine => "Mine",
            Self::Reapprove => "Re-approve",
            Self::Unresolved => "Unresolved",
            Self::NoOwner => "No owner",
        }
    }

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::HighAndUp => "1",
            Self::CanStart => "2",
            Self::Blocked => "3",
            Self::NeedsYou => "4",
            Self::Mine => "5",
            Self::Reapprove => "6",
            Self::Unresolved => "7",
            Self::NoOwner => "8",
        }
    }

    #[must_use]
    pub(crate) fn matches(self, work: &WorkRow, who: Who<'_>) -> bool {
        match self {
            Self::NeedsYou => who.needs_you(work),
            Self::Mine => who.mine(work),
            Self::Reapprove => work_people::needs_reapproval(work),
            Self::Unresolved => work_people::unresolved(work) > 0,
            Self::NoOwner => work_people::unowned(work),
            Self::HighAndUp => row_priority(work) <= 1,
            Self::CanStart => ready_of(work) == Ready::Yes,
            Self::Blocked => blocked(work),
        }
    }
}

/// Neither free to start nor being worked on.
#[must_use]
pub(crate) fn blocked(work: &WorkRow) -> bool {
    ready_of(work) == Ready::No && matches!(work.status, WorkStatus::Todo | WorkStatus::Blocked)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChipState {
    pub chip: Chip,
    pub count: usize,
    pub on: bool,
}

#[must_use]
pub fn chip_states(
    list: Option<&Worklist>,
    chips: &BTreeSet<Chip>,
    needs_you: &BTreeSet<String>,
) -> [ChipState; 8] {
    Chip::ALL.map(|chip| ChipState {
        chip,
        count: list.map_or(0, |list| {
            let who = Who {
                viewers: &list.viewers,
                needs_you,
            };

            list.rows
                .iter()
                .filter(|work| chip.matches(work, who))
                .count()
        }),
        on: chips.contains(&chip),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row<'model> {
    pub work: &'model WorkRow,
    pub ready: Ready,
    pub viewers: &'model [String],
}

#[must_use]
pub const fn ready_of(work: &WorkRow) -> Ready {
    if matches!(work.status, WorkStatus::InProgress) {
        return Ready::Wip;
    }

    let ready = match &work.ranking {
        Some(ranking) => ranking.ready,
        // A server that does not rank: only a ticket with no blocker is known free.
        None => matches!(work.status, WorkStatus::Todo) && work.blocked_by.is_empty(),
    };

    if ready { Ready::Yes } else { Ready::No }
}

/// Epic title, else key, else blank.
#[must_use]
pub fn epic_text(work: &WorkRow) -> &str {
    [work.epic_title.as_deref(), work.epic.as_deref()]
        .into_iter()
        .flatten()
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

/// Link, else id.
#[must_use]
pub fn row_key(work: &WorkRow) -> &str {
    if work.url.is_empty() {
        &work.id
    } else {
        &work.url
    }
}

/// The repo and [`row_key`], so that tickets sharing a link or id stay apart.
pub(crate) fn row_identity(work: &WorkRow) -> String {
    format!("{}|{}", work.repo, row_key(work))
}

/// Ids up to 40 digits sort in number order.
const DIGIT_WIDTH: usize = 40;

/// Digit runs padded, so text order is number order.
pub(crate) fn natural_key(id: &str) -> String {
    let mut key = String::with_capacity(id.len().saturating_add(DIGIT_WIDTH));
    let mut digits = String::new();
    for ch in id.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        pad_into(&mut key, &mut digits);
        key.push(ch);
    }
    pad_into(&mut key, &mut digits);

    key
}

fn pad_into(key: &mut String, digits: &mut String) {
    for _fill in digits.len()..DIGIT_WIDTH {
        if digits.is_empty() {
            break;
        }
        key.push('0');
    }
    key.push_str(digits);
    digits.clear();
}

fn matches(work: &WorkRow, words: &[String]) -> bool {
    let hay = [work.id.as_str(), work.title.as_str(), epic_text(work)]
        .into_iter()
        .chain(work.labels.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();

    words.iter().all(|word| hay.contains(word.as_str()))
}

#[must_use]
pub fn rows<'model>(list: &'model Worklist, query: &Query) -> Vec<Row<'model>> {
    let words: Vec<String> = query
        .filter
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    arranged(list, query.sort, |work| matches(work, &words))
}

#[must_use]
pub fn ticket_rows<'model>(
    list: &'model Worklist,
    query: &Query,
    chips: &BTreeSet<Chip>,
    needs_you: &BTreeSet<String>,
) -> Vec<Row<'model>> {
    let who = Who {
        viewers: &list.viewers,
        needs_you,
    };
    arranged(list, query.sort, |work| {
        let stream = work.ranking.as_ref().map(|ranking| ranking.stream);

        query
            .project
            .as_deref()
            .is_none_or(|project| in_project(work, project))
            && chips.iter().all(|chip| chip.matches(work, who))
            && matches_row(work, stream, &query.filter)
    })
}

fn arranged(list: &Worklist, sort: Sort, keep: impl Fn(&WorkRow) -> bool) -> Vec<Row<'_>> {
    let mut kept: Vec<Row<'_>> = list
        .rows
        .iter()
        .filter(|work| keep(work))
        .map(|work| Row {
            work,
            ready: ready_of(work),
            viewers: &list.viewers,
        })
        .collect();

    match sort {
        Sort::Ranked => {}
        Sort::Epic => kept.sort_by_cached_key(|row| {
            let text = epic_text(row.work);
            (text.is_empty(), text.to_owned())
        }),
        Sort::Priority => kept.sort_by_key(|row| (row.work.priority.is_none(), row.work.priority)),
        Sort::Item => kept.sort_by_cached_key(|row| natural_key(&row.work.id)),
    }

    kept
}

/// A Jira ticket is of every repo on its project.
pub(crate) fn in_project(work: &WorkRow, project: &str) -> bool {
    work.repos.as_ref().map_or_else(
        || work.repo == project,
        |repos| repos.iter().any(|repo| repo == project),
    )
}

/// The repos the list's tickets are of.
pub(crate) fn projects_of(list: &Worklist) -> BTreeSet<&str> {
    list.rows
        .iter()
        .flat_map(|work| {
            work.repos.as_ref().map_or_else(
                || vec![work.repo.as_str()],
                |repos| repos.iter().map(String::as_str).collect(),
            )
        })
        .collect()
}

/// Decides whether the epic sort is offered.
#[must_use]
pub fn has_epic(list: &Worklist) -> bool {
    list.rows.iter().any(|work| !epic_text(work).is_empty())
}

/// The row with `key` if present, else the same index clamped to the list.
#[must_use]
pub fn selected_after(rows: &[Row<'_>], key: Option<&str>, index: usize) -> usize {
    key.and_then(|wanted| rows.iter().position(|row| row_identity(row.work) == wanted))
        .unwrap_or_else(|| index.min(rows.len().saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::Ranking;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn work(id: &str, status: WorkStatus) -> WorkRow {
        WorkRow {
            repo: "app".to_owned(),
            repos: None,
            id: id.to_owned(),
            title: format!("title of {id}"),
            url: format!("https://example.test/{id}"),
            status,
            state: None,
            labels: Vec::new(),
            blocked_by: Vec::new(),
            finished_blockers: Vec::new(),
            subtask_progress: None,
            parent: None,
            epic: None,
            epic_title: None,
            epic_progress: None,
            level: None,
            initiative: None,
            initiative_title: None,
            links: Vec::new(),
            guesses: Vec::new(),
            priority: None,
            place: None,
            kind: None,
            updated_at: String::new(),
            owner: None,
            pr: None,
            frees: None,
            decor: None,
            ranking: None,
        }
    }

    fn list(rows: Vec<WorkRow>) -> Worklist {
        Worklist {
            at: 0,
            columns: Vec::new(),
            viewers: Vec::new(),
            scope: None,
            rows,
            notes: Vec::new(),
            levels: ob_proto::gui::LevelMapping::default(),
        }
    }

    fn ids<'model>(rows: &[Row<'model>]) -> Vec<&'model str> {
        rows.iter().map(|row| row.work.id.as_str()).collect()
    }

    #[test]
    fn readiness_follows_status_and_blockers() {
        let mut blocked = work("b", WorkStatus::Todo);
        blocked.blocked_by = vec!["app#1".to_owned()];
        let got = [
            work("a", WorkStatus::Todo),
            blocked,
            work("c", WorkStatus::InProgress),
            work("d", WorkStatus::Done),
        ]
        .map(|row| ready_of(&row));

        assert_eq!(got, [Ready::Yes, Ready::No, Ready::Wip, Ready::No]);
    }

    #[test]
    fn a_ranked_ticket_is_ready_when_the_server_says_its_blockers_are_done() {
        let mut freed = work("a", WorkStatus::Todo);
        freed.blocked_by = vec!["app#1".to_owned()];
        freed.ranking = Some(Ranking {
            rank: 1,
            ready: true,
            stream: 1,
            reasons: Vec::new(),
            silenced: false,
        });

        assert_eq!(ready_of(&freed), Ready::Yes);
    }

    #[test]
    fn item_sort_reads_numbers_as_numbers() {
        let model = list(vec![
            work("ENG-1000", WorkStatus::Todo),
            work("ENG-999", WorkStatus::Todo),
            work("ENG-12", WorkStatus::Todo),
            work("ENG-1000000000000", WorkStatus::Todo),
            work("ENG-999999999999", WorkStatus::Todo),
        ]);
        let query = Query {
            sort: Sort::Item,
            filter: String::new(),
            ..Query::default()
        };

        assert_eq!(
            ids(&rows(&model, &query)),
            [
                "ENG-12",
                "ENG-999",
                "ENG-1000",
                "ENG-999999999999",
                "ENG-1000000000000"
            ]
        );
    }

    #[test]
    fn priority_and_epic_sorts_put_missing_values_last_and_keep_rank_among_equals() {
        let mut first = work("1", WorkStatus::Todo);
        first.priority = Some(2);
        first.epic_title = Some("zeta".to_owned());
        let none = work("2", WorkStatus::Todo);
        let mut p0 = work("3", WorkStatus::Todo);
        p0.priority = Some(0);
        p0.epic = Some("alpha-key".to_owned());
        let mut also_p2 = work("4", WorkStatus::Todo);
        also_p2.priority = Some(2);
        let model = list(vec![first, none, p0, also_p2]);
        let by = |sort| Query {
            sort,
            filter: String::new(),
            ..Query::default()
        };

        assert_eq!(
            ids(&rows(&model, &by(Sort::Priority))),
            ["3", "1", "4", "2"]
        );
        assert_eq!(ids(&rows(&model, &by(Sort::Epic))), ["3", "1", "2", "4"]);
        assert_eq!(ids(&rows(&model, &by(Sort::Ranked))), ["1", "2", "3", "4"]);
    }

    #[rstest]
    #[case::title_any_case("TITLE OF 2", &["2"])]
    #[case::all_words("title bug", &["1"])]
    #[case::epic_text("epic", &["2"])]
    #[case::nothing("zzz", &[])]
    #[case::blank("  ", &["1", "2"])]
    fn the_filter_needs_every_word(#[case] filter: &str, #[case] want: &[&str]) {
        let mut tagged = work("1", WorkStatus::Todo);
        tagged.labels = vec!["bug".to_owned()];
        let mut epic = work("2", WorkStatus::Todo);
        epic.epic_title = Some("big epic".to_owned());
        let model = list(vec![tagged, epic]);
        let query = Query {
            sort: Sort::Ranked,
            filter: filter.to_owned(),
            ..Query::default()
        };

        assert_eq!(ids(&rows(&model, &query)), want);
    }

    #[rstest]
    #[case::title_any_case("TITLE OF 2", &["2"])]
    #[case::all_words("title of 1", &["1"])]
    #[case::label("label:BU", &["1"])]
    #[case::stream_field("stream:3", &["2"])]
    #[case::stream_short("s3", &["2"])]
    #[case::status("status:blocked", &["2"])]
    #[case::bare_label_is_not_text("bug", &[])]
    #[case::blank("  ", &["1", "2"])]
    fn the_filter_takes_the_tui_terms(#[case] filter: &str, #[case] want: &[&str]) {
        let mut tagged = work("1", WorkStatus::Todo);
        tagged.labels = vec!["bug".to_owned()];
        let mut streamed = work("2", WorkStatus::Blocked);
        streamed.ranking = Some(Ranking {
            rank: 1,
            ready: false,
            stream: 3,
            reasons: Vec::new(),
            silenced: false,
        });
        let model = list(vec![tagged, streamed]);
        let query = Query {
            sort: Sort::Ranked,
            filter: filter.to_owned(),
            ..Query::default()
        };

        assert_eq!(
            ids(&ticket_rows(
                &model,
                &query,
                &BTreeSet::new(),
                &BTreeSet::new()
            )),
            want
        );
    }

    #[rstest]
    #[case::high_and_up(&[Chip::HighAndUp], &["field", "label"])]
    #[case::can_start(&[Chip::CanStart], &["field", "low"])]
    #[case::blocked(&[Chip::Blocked], &["label"])]
    #[case::both_must_hold(&[Chip::HighAndUp, Chip::CanStart], &["field"])]
    fn chips_narrow_the_rows(#[case] chips: &[Chip], #[case] want: &[&str]) {
        let mut field = work("field", WorkStatus::Todo);
        field.priority = Some(0);
        let mut label = work("label", WorkStatus::Todo);
        label.labels = vec!["p1".to_owned()];
        label.blocked_by = vec!["app#9".to_owned()];
        let mut low = work("low", WorkStatus::Todo);
        low.priority = Some(2);
        let wip = work("wip", WorkStatus::InProgress);
        let model = list(vec![field, label, low, wip]);
        let on = chips.iter().copied().collect();

        assert_eq!(
            ids(&ticket_rows(
                &model,
                &Query::default(),
                &on,
                &BTreeSet::new()
            )),
            want
        );
    }

    #[rstest]
    #[case::needs_you(Chip::NeedsYou, &["waiting"])]
    #[case::mine(Chip::Mine, &["waiting"])]
    #[case::reapprove(Chip::Reapprove, &["stale"])]
    #[case::unresolved(Chip::Unresolved, &["stale"])]
    #[case::no_owner(Chip::NoOwner, &["stale"])]
    fn the_people_chips_narrow_the_rows(#[case] chip: Chip, #[case] want: &[&str]) {
        let mut waiting = work("waiting", WorkStatus::Todo);
        waiting.owner = Some("me".to_owned());
        let mut stale = work("stale", WorkStatus::Todo);
        stale.pr = serde_json::from_value(serde_json::json!({
            "number": 1, "url": "", "state": "open",
            "reviewers": [{"login": "ann", "state": "reapprove"}],
            "unresolved": [{"author": "ann", "path": "a.rs", "body": "why"}],
        }))
        .expect("a pr");
        let done = work("done", WorkStatus::Done);
        let mut held = done.clone();
        held.id = "held".to_owned();
        held.owner = Some("bo".to_owned());
        let mut model = list(vec![waiting, stale, done, held]);
        model.viewers = vec!["me".to_owned()];
        let needs_you = ["https://example.test/waiting".to_owned()].into();

        let got = ticket_rows(&model, &Query::default(), &[chip].into(), &needs_you);

        assert_eq!(ids(&got), want);
    }

    #[test]
    fn chip_counts_cover_every_row_whatever_is_filtered() {
        let mut urgent = work("1", WorkStatus::Todo);
        urgent.priority = Some(1);
        let model = list(vec![urgent, work("2", WorkStatus::Blocked)]);
        let on = [Chip::Blocked].into();

        let got =
            chip_states(Some(&model), &on, &BTreeSet::new()).map(|state| (state.count, state.on));

        assert_eq!(
            got,
            [
                (1, false),
                (0, false),
                (1, false),
                (1, true),
                (0, false),
                (0, false),
                (0, false),
                (2, false),
            ]
        );
    }

    #[test]
    fn the_cursor_follows_its_ticket_through_a_resort() {
        let model = list(vec![
            work("3", WorkStatus::Todo),
            work("1", WorkStatus::Todo),
            work("2", WorkStatus::Todo),
        ]);
        let ranked = rows(&model, &Query::default());
        let key = row_identity(ranked[0].work);
        let sorted = rows(
            &model,
            &Query {
                sort: Sort::Item,
                filter: String::new(),
                project: None,
            },
        );

        assert_eq!(selected_after(&sorted, Some(&key), 0), 2);
        assert_eq!(selected_after(&sorted, Some("gone"), 9), 2);
        assert_eq!(selected_after(&[], None, 5), 0);
    }

    #[test]
    fn the_sort_key_cycles_and_skips_epic_when_no_ticket_has_one() {
        let with: Vec<Sort> = std::iter::successors(Some(Sort::Ranked), |sort| {
            Some(sort.next(true)).filter(|next| *next != Sort::Ranked)
        })
        .collect();
        let without = Sort::Ranked.next(false);

        assert_eq!(with, [Sort::Ranked, Sort::Epic, Sort::Priority, Sort::Item]);
        assert_eq!(without, Sort::Priority);
    }

    #[test]
    fn the_recorded_worklist_fixture_loads_into_rows() {
        let text = include_str!("../../../proto/fixtures/gui/gui-worklist.full.json");
        let model: Worklist = serde_json::from_str(text).expect("fixture parses");

        let got: Vec<(String, Ready)> = rows(&model, &Query::default())
            .iter()
            .map(|row| (row.work.id.clone(), row.ready))
            .collect();

        assert_eq!(
            got,
            [("1".to_owned(), Ready::Yes), ("2".to_owned(), Ready::Wip)]
        );
        assert!(has_epic(&model));
    }
}
