use ob_proto::gui::{WorkPrState, WorkRow, Worklist};
use ob_worklist::row_priority;

use crate::lines::Span;
use crate::work_start::{StartButton, Starts};
use crate::worklist::row_key;

const SHOWN: usize = 4;
const LOWEST_PRIORITY: u8 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picks {
    pub summary: String,
    pub picks: Vec<Pick>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub key: String,
    pub id: String,
    pub priority: Option<String>,
    pub title: String,
    pub why: String,
    pub start: Vec<StartButton>,
    pub notes: Vec<Span>,
}

pub(crate) fn picks(list: &Worklist, starts: &Starts) -> Option<Picks> {
    let mut ready: Vec<_> = list
        .rows
        .iter()
        .filter(|work| !under_review(work))
        .filter_map(|work| {
            work.ranking
                .as_ref()
                .filter(|ranking| ranking.ready && !ranking.silenced)
                .map(|ranking| (ranking, work))
        })
        .collect();
    ready.sort_by_key(|(ranking, _)| ranking.rank);

    let summary = match ready.len() {
        0 => return None,
        1 => "1 ticket has nothing in the way".to_owned(),
        count => format!("{count} tickets have nothing in the way. Highest priority first."),
    };
    let picks = ready
        .into_iter()
        .take(SHOWN)
        .map(|(ranking, work)| pick(work, &ranking.reasons, starts))
        .collect();

    Some(Picks { summary, picks })
}

fn under_review(work: &WorkRow) -> bool {
    work.pr
        .as_ref()
        .is_some_and(|pr| matches!(pr.state, WorkPrState::Open | WorkPrState::Draft))
}

fn pick(work: &WorkRow, reasons: &[String], starts: &Starts) -> Pick {
    Pick {
        key: row_key(work).to_owned(),
        id: work.id.clone(),
        priority: Some(row_priority(work))
            .filter(|priority| *priority <= LOWEST_PRIORITY)
            .map(|priority| format!("P{priority}")),
        title: work.title.clone(),
        why: why(reasons),
        start: starts.buttons(work, "Start loop"),
        notes: starts.notes(work),
    }
}

fn clause(reason: &str) -> String {
    if let Some(priority) = reason.strip_prefix("priority p") {
        return format!("priority P{priority}");
    }
    if let Some(class) = reason.strip_prefix("class ") {
        return format!("in the {class} class");
    }
    match reason.strip_prefix("unblocks ") {
        Some("1") => "unblocks 1 ticket".to_owned(),
        Some(count) => format!("unblocks {count} tickets"),
        None if reason == "parent in progress" => "its parent is in progress".to_owned(),
        None => reason.to_owned(),
    }
}

fn why(reasons: &[String]) -> String {
    let mut clauses: Vec<String> = reasons
        .iter()
        .filter(|reason| *reason != "ready")
        .map(|reason| clause(reason))
        .collect();
    let Some(last) = clauses.pop() else {
        return "Nothing is in its way".to_owned();
    };
    let joined = if clauses.is_empty() {
        last
    } else {
        format!("{} and {last}", clauses.join(", "))
    };
    let mut letters = joined.chars();

    letters
        .next()
        .map_or_default(|first| format!("{}{}.", first.to_uppercase(), letters.as_str()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    fn row(id: u32, rank: u32) -> Value {
        json!({
            "id": id.to_string(), "title": format!("t{id}"), "status": "todo", "url": "",
            "repo": "app", "labels": [], "blockedBy": [], "updatedAt": "",
            "rank": rank, "ready": true, "stream": 1, "reasons": ["ready"], "silenced": false
        })
    }

    fn ranked(mut row: Value, field: &str, value: bool) -> Value {
        row[field] = json!(value);
        row
    }

    fn with_pr(mut row: Value, state: &str) -> Value {
        row["pr"] =
            json!({ "number": 1, "url": "", "state": state, "reviewers": [], "unresolved": [] });
        row
    }

    fn list(rows: &[Value]) -> Worklist {
        serde_json::from_value(json!({ "at": 0, "rows": rows, "notes": [] })).expect("a worklist")
    }

    #[test]
    fn suggests_the_best_ranked_ready_tickets_that_are_not_muted() {
        let list = list(&[
            row(1, 6),
            row(2, 2),
            ranked(row(3, 1), "ready", false),
            ranked(row(4, 3), "silenced", true),
            row(5, 4),
            row(6, 5),
            row(7, 7),
        ]);

        let found = picks(&list, &Starts::default()).expect("ready tickets");

        let ids: Vec<&str> = found.picks.iter().map(|pick| pick.id.as_str()).collect();
        assert_eq!(ids, ["2", "5", "6", "1"]);
        assert_eq!(
            found.summary,
            "5 tickets have nothing in the way. Highest priority first."
        );
    }

    #[test]
    fn suggests_nothing_when_no_ticket_is_ready() {
        let list = list(&[ranked(row(1, 1), "ready", false)]);

        assert_eq!(picks(&list, &Starts::default()), None);
    }

    #[test]
    fn leaves_out_tickets_whose_pull_request_is_still_open() {
        let list = list(&[
            with_pr(row(1, 1), "open"),
            with_pr(row(2, 2), "draft"),
            with_pr(row(3, 3), "merged"),
        ]);

        let found = picks(&list, &Starts::default()).expect("one ticket");

        let ids: Vec<&str> = found.picks.iter().map(|pick| pick.id.as_str()).collect();
        assert_eq!(ids, ["3"]);
    }

    #[rstest]
    #[case::only_ready(&["ready"], "Nothing is in its way")]
    #[case::one_reason(&["ready", "priority p1"], "Priority P1.")]
    #[case::all_reasons(
        &["ready", "priority p0", "class urgent", "unblocks 2", "parent in progress"],
        "Priority P0, in the urgent class, unblocks 2 tickets and its parent is in progress."
    )]
    #[case::one_unblocked(&["ready", "unblocks 1"], "Unblocks 1 ticket.")]
    #[case::unknown_reason(&["ready", "due today"], "Due today.")]
    fn says_why_in_one_sentence(#[case] reasons: &[&str], #[case] want: &str) {
        let reasons: Vec<String> = reasons.iter().map(|&reason| reason.to_owned()).collect();

        assert_eq!(why(&reasons), want);
    }
}
