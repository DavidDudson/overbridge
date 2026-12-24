//! The rows of the worklist pane: the server's ranked list, filtered and re-sorted for what the user asked.
//!
//! The server sends the list in rank order, so `Sort::Ranked` shows it as it came and every other sort keeps that order
//! among equal values (the sorts are stable). Rows borrow the model; nothing is copied per redraw.

use ob_proto::gui::{WorkRow, WorkStatus, Worklist};

/// Whether a ticket can be started now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ready {
    /// To do and not blocked.
    Yes,
    /// Already in progress.
    Wip,
    /// Blocked, done or not yet known.
    No,
}

/// How the list is ordered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    /// The server's rank order.
    #[default]
    Ranked,
    /// By epic title, tickets with no epic last.
    Epic,
    /// By priority, p0 first, tickets with none last.
    Priority,
    /// By item id, `ENG-999` before `ENG-1000`.
    Item,
}

impl Sort {
    /// The sort after this one when the user presses the sort key: epic only when some ticket has one, and after
    /// the last the list goes back to the server's order.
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

/// What the user asked of the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// The order.
    pub sort: Sort,
    /// Words that must all appear (any case) in a ticket's id, title, labels or epic.
    pub filter: String,
}

/// One ticket to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row<'model> {
    /// The ticket.
    pub work: &'model WorkRow,
    /// Whether it can be started.
    pub ready: Ready,
}

/// The ticket's readiness.
#[must_use]
pub const fn ready_of(work: &WorkRow) -> Ready {
    if matches!(work.status, WorkStatus::InProgress) {
        return Ready::Wip;
    }

    let ready = match &work.ranking {
        Some(ranking) => ranking.ready,
        // a server that does not rank: only a ticket with no blocker is known to be free
        None => matches!(work.status, WorkStatus::Todo) && work.blocked_by.is_empty(),
    };

    if ready { Ready::Yes } else { Ready::No }
}

/// The epic column's text: the epic's title, else its key, else blank.
#[must_use]
pub fn epic_text(work: &WorkRow) -> &str {
    [work.epic_title.as_deref(), work.epic.as_deref()]
        .into_iter()
        .flatten()
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

/// What keeps the cursor on a ticket across a redraw: its link, else its id.
#[must_use]
pub fn row_key(work: &WorkRow) -> &str {
    if work.url.is_empty() {
        &work.id
    } else {
        &work.url
    }
}

/// Digits a number is padded to, so ids up to 40 digits sort in number order.
const DIGIT_WIDTH: usize = 40;

/// The id with each digit run padded, so it sorts as text in number order.
fn natural_key(id: &str) -> String {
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

/// The rows to draw for `query`, in order.
#[must_use]
pub fn rows<'model>(list: &'model Worklist, query: &Query) -> Vec<Row<'model>> {
    let words: Vec<String> = query
        .filter
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let mut kept: Vec<Row<'model>> = list
        .rows
        .iter()
        .filter(|work| matches(work, &words))
        .map(|work| Row {
            work,
            ready: ready_of(work),
        })
        .collect();

    match query.sort {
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

/// Whether any ticket of the list has an epic, which decides whether the epic sort is offered.
#[must_use]
pub fn has_epic(list: &Worklist) -> bool {
    list.rows.iter().any(|work| !epic_text(work).is_empty())
}

/// Where the cursor goes after the rows changed: the row with `key` if it is still there, else the same index
/// clamped to the list.
#[must_use]
pub fn selected_after(rows: &[Row<'_>], key: Option<&str>, index: usize) -> usize {
    key.and_then(|wanted| rows.iter().position(|row| row_key(row.work) == wanted))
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
            labels: Vec::new(),
            blocked_by: Vec::new(),
            parent: None,
            epic: None,
            epic_title: None,
            level: None,
            initiative: None,
            initiative_title: None,
            links: Vec::new(),
            guesses: Vec::new(),
            priority: None,
            kind: None,
            updated_at: String::new(),
            owner: None,
            pr: None,
            frees: None,
            ranking: None,
        }
    }

    fn list(rows: Vec<WorkRow>) -> Worklist {
        Worklist {
            at: 0,
            rows,
            notes: Vec::new(),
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
        };

        assert_eq!(ids(&rows(&model, &query)), want);
    }

    #[test]
    fn the_cursor_follows_its_ticket_through_a_resort() {
        let model = list(vec![
            work("3", WorkStatus::Todo),
            work("1", WorkStatus::Todo),
            work("2", WorkStatus::Todo),
        ]);
        let ranked = rows(&model, &Query::default());
        let key = row_key(ranked[0].work).to_owned();
        let sorted = rows(
            &model,
            &Query {
                sort: Sort::Item,
                filter: String::new(),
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
