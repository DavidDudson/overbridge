use std::collections::BTreeMap;

use ob_proto::gui::{Armada, ArmadaItem, ArmadaStatus, Armadas, WorkPrState, WorkRow, Worklist};
use ob_worklist::{row_priority, row_repos};

use crate::armada_pane;
use crate::lines::Span;
use crate::work_start::{StartButton, Starts};
use crate::worklist::row_key;

/// By item key, the armada a ticket is in and where it has it.
pub(crate) type Members = BTreeMap<String, (String, Span)>;

const SHOWN: usize = 4;
const LOWEST_PRIORITY: u8 = 8;
const LOOP: &str = "loop";

/// How many at once the user can choose, from 1.
pub const MOST_AT_ONCE: u32 = 3;

/// The loop queue as last read, and the number to start it with.
#[derive(Debug)]
pub(crate) struct Looping {
    armada: Option<Armada>,
    /// The keys an unfinished armada holds, which the loop cannot take.
    taken: Vec<String>,
    members: Members,
    at_once: u32,
}

impl Default for Looping {
    fn default() -> Self {
        Self {
            armada: None,
            taken: Vec::new(),
            members: Members::new(),
            at_once: 1,
        }
    }
}

impl Looping {
    /// A body that is not the armadas view changes nothing. Returns whether the loop changed.
    pub(crate) fn apply(&mut self, body: &str) -> bool {
        let Ok(view) = serde_json::from_str::<Armadas>(body) else {
            return false;
        };
        let members = members(&view.armadas);
        let (loops, others): (Vec<_>, Vec<_>) = view
            .armadas
            .into_iter()
            .partition(|armada| armada.name == LOOP && armada.at_once.is_some());
        let found = loops.into_iter().next();
        let taken: Vec<String> = others
            .into_iter()
            .filter(|armada| !armada.items.iter().all(|item| landed(item.status)))
            .flat_map(|armada| armada.items)
            .map(|item| item.key)
            .collect();
        let changed = found != self.armada || taken != self.taken || members != self.members;
        self.members = members;
        self.armada = found;
        self.taken = taken;

        changed
    }

    pub(crate) const fn members(&self) -> &Members {
        &self.members
    }

    pub(crate) fn choose(&mut self, at_once: u32) {
        self.at_once = at_once.clamp(1, MOST_AT_ONCE);
    }

    pub(crate) const fn at_once(&self) -> u32 {
        self.at_once
    }

    fn count(&self, wanted: impl Fn(&ArmadaItem) -> bool) -> usize {
        self.armada.as_ref().map_or(0, |armada| {
            armada.items.iter().filter(|item| wanted(item)).count()
        })
    }

    fn running(&self) -> usize {
        self.count(|item| item.status == ArmadaStatus::Running && !item.waiting)
    }

    fn left(&self) -> usize {
        self.count(|item| item.status == ArmadaStatus::Pending && !item.held)
    }

    /// Still starting what it lists, or finishing it.
    fn busy(&self) -> bool {
        self.armada.as_ref().is_some_and(|armada| !armada.paused)
            && (self.count(|item| item.status == ArmadaStatus::Running) > 0 || self.left() > 0)
    }

    fn state(&self, work: &WorkRow) -> Option<&'static str> {
        let armada = self.armada.as_ref()?;
        let item = armada
            .items
            .iter()
            .find(|item| item.id == work.id && row_repos(work).contains(&item.repo.as_str()))?;

        match item.status {
            ArmadaStatus::Running if item.waiting => Some("Waiting on you"),
            ArmadaStatus::Running => Some("Agent working"),
            ArmadaStatus::Pending if item.held => Some("Blocked"),
            ArmadaStatus::Pending if !armada.paused => Some("Up next"),
            ArmadaStatus::Stalled => Some("Stalled"),
            ArmadaStatus::Pending
            | ArmadaStatus::PrOpen
            | ArmadaStatus::Merged
            | ArmadaStatus::Dropped
            | ArmadaStatus::Unknown => None,
        }
    }

    /// What the heading says while the loop holds something.
    fn summary(&self) -> Option<String> {
        let (running, left) = (self.running(), self.left());
        let stuck = [
            (
                self.count(|item| item.status == ArmadaStatus::Running && item.waiting),
                "waiting on you",
            ),
            (
                self.count(|item| item.status == ArmadaStatus::Pending && item.held),
                "blocked",
            ),
            (
                self.count(|item| item.status == ArmadaStatus::Stalled),
                "stalled",
            ),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!(" {count} {what}."))
        .collect::<Vec<_>>()
        .concat();

        if self.busy() {
            return Some(format!("Looping. {running} running, {left} to go.{stuck}"));
        }
        (running > 0 || !stuck.is_empty())
            .then(|| format!("{running} running, {left} left to pick up.{stuck}"))
    }
}

/// An unfinished item wins over a landed one of the same ticket, else the first armada.
fn members(armadas: &[Armada]) -> Members {
    let mut found: Vec<_> = armadas
        .iter()
        .flat_map(|armada| armada.items.iter().map(move |item| (armada, item)))
        .collect();
    found.sort_by_key(|(_, item)| armada_pane::landed(item));

    found
        .into_iter()
        .rev()
        .map(|(armada, item)| {
            let member = (armada.name.clone(), armada_pane::state(item));

            (item.key.clone(), member)
        })
        .collect()
}

const fn landed(status: ArmadaStatus) -> bool {
    matches!(status, ArmadaStatus::Merged | ArmadaStatus::Dropped)
}

/// What the heading offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopControl {
    /// No ready ticket names one repo.
    None,
    Start {
        at_once: u32,
        all: usize,
    },
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picks {
    pub summary: String,
    pub control: LoopControl,
    pub picks: Vec<Pick>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub key: String,
    pub id: String,
    pub priority: Option<String>,
    pub title: String,
    pub why: String,
    /// Where the loop has the ticket.
    pub state: Option<&'static str>,
    pub start: Vec<StartButton>,
    pub notes: Vec<Span>,
}

fn ready_rows(list: &Worklist) -> Vec<(&[String], &WorkRow)> {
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

    ready
        .into_iter()
        .map(|(ranking, work)| (ranking.reasons.as_slice(), work))
        .collect()
}

/// The ready tickets the loop can take, best first: one of several repos is left to the user.
pub(crate) fn loop_items(list: &Worklist, looping: &Looping) -> Vec<String> {
    ready_rows(list)
        .into_iter()
        .filter_map(|(_, work)| match row_repos(work).as_slice() {
            [repo] => Some(format!("{repo}#{}", work.id)),
            _ => None,
        })
        .filter(|key| !looping.taken.contains(key))
        .collect()
}

pub(crate) fn picks(list: &Worklist, starts: &Starts, looping: &Looping) -> Option<Picks> {
    let ready = ready_rows(list);
    let busy = looping.busy();

    let summary = match (looping.summary(), ready.len()) {
        (Some(summary), _) => summary,
        (None, 0) => return None,
        (None, 1) => "1 ticket has nothing in the way".to_owned(),
        (None, count) => {
            format!("{count} tickets have nothing in the way. Highest priority first.")
        }
    };
    let control = match (busy, loop_items(list, looping).len()) {
        (true, _) => LoopControl::Stop,
        (false, 0) => LoopControl::None,
        (false, all) => LoopControl::Start {
            at_once: looping.at_once(),
            all,
        },
    };
    let picks = ready
        .into_iter()
        .take(SHOWN)
        .map(|(reasons, work)| {
            let state = looping.state(work);
            let pick = pick(work, reasons, starts);

            Pick {
                start: if busy || state.is_some() {
                    Vec::new()
                } else {
                    pick.start
                },
                state,
                ..pick
            }
        })
        .collect();

    Some(Picks {
        summary,
        control,
        picks,
    })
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
        state: None,
        start: starts.buttons(work, "Loop"),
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

        let found = picks(&list, &Starts::default(), &Looping::default()).expect("ready tickets");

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

        assert_eq!(picks(&list, &Starts::default(), &Looping::default()), None);
    }

    #[test]
    fn leaves_out_tickets_whose_pull_request_is_still_open() {
        let list = list(&[
            with_pr(row(1, 1), "open"),
            with_pr(row(2, 2), "draft"),
            with_pr(row(3, 3), "merged"),
        ]);

        let found = picks(&list, &Starts::default(), &Looping::default()).expect("one ticket");

        let ids: Vec<&str> = found.picks.iter().map(|pick| pick.id.as_str()).collect();
        assert_eq!(ids, ["3"]);
    }

    fn looping(paused: bool, items: &[(&str, &str)]) -> Looping {
        let items: Vec<Value> = items
            .iter()
            .map(|(id, status)| {
                json!({ "key": format!("app#{id}"), "repo": "app", "id": id, "title": "", "status": status })
            })
            .collect();
        let mut looping = Looping::default();
        looping.apply(
            &json!({ "armadas": [
                { "name": "loop", "mode": "pr", "paused": paused, "atOnce": 2, "items": items }
            ] })
            .to_string(),
        );

        looping
    }

    #[rstest]
    #[case::going(
        false,
        "Looping. 1 running, 1 to go.",
        LoopControl::Stop,
        [(Some("Agent working"), 0), (Some("Up next"), 0), (None, 0)]
    )]
    #[case::stopped_after_these(
        true,
        "1 running, 1 left to pick up.",
        LoopControl::Start { at_once: 1, all: 3 },
        [(Some("Agent working"), 0), (None, 1), (None, 1)]
    )]
    fn shows_what_the_loop_is_doing(
        #[case] paused: bool,
        #[case] summary: &str,
        #[case] control: LoopControl,
        #[case] rows: [(Option<&str>, usize); 3],
    ) {
        let list = list(&[row(1, 1), row(2, 2), row(3, 3)]);
        let looping = looping(paused, &[("1", "running"), ("2", "pending")]);

        let found = picks(&list, &Starts::default(), &looping).expect("picks");

        let seen: Vec<_> = found
            .picks
            .iter()
            .map(|pick| (pick.state, pick.start.len()))
            .collect();
        assert_eq!(
            (found.summary.as_str(), found.control, seen),
            (summary, control, rows.to_vec())
        );
    }

    #[test]
    fn says_which_loop_tickets_are_stuck_and_skips_another_armadas() {
        let list = list(&[row(1, 1), row(2, 2), row(3, 3), row(4, 4)]);
        let item = |id: &str, status: &str, extra: &str| {
            let mut item = json!({ "key": format!("app#{id}"), "repo": "app", "id": id, "title": "", "status": status });
            item[extra] = json!(true);
            item
        };
        let mut looping = Looping::default();
        looping.apply(
            &json!({ "armadas": [
                { "name": "loop", "mode": "pr", "paused": false, "atOnce": 1, "items": [
                    item("1", "running", "waiting"),
                    item("2", "pending", "held"),
                    item("3", "stalled", "frozen"),
                ] },
                { "name": "night", "mode": "pr", "paused": false, "items": [item("4", "pending", "x")] },
            ] })
            .to_string(),
        );

        let found = picks(&list, &Starts::default(), &looping).expect("picks");

        let states: Vec<_> = found.picks.iter().map(|pick| pick.state).collect();
        assert_eq!(
            (found.summary.as_str(), states, loop_items(&list, &looping)),
            (
                "Looping. 0 running, 0 to go. 1 waiting on you. 1 blocked. 1 stalled.",
                vec![
                    Some("Waiting on you"),
                    Some("Blocked"),
                    Some("Stalled"),
                    None
                ],
                vec!["app#1".to_owned(), "app#2".to_owned(), "app#3".to_owned()]
            )
        );
    }

    #[test]
    fn loops_ready_tickets_of_one_repo_best_first() {
        let mut two = row(3, 3);
        two["repos"] = json!(["app", "api"]);
        let list = list(&[row(2, 2), row(1, 1), two]);

        assert_eq!(loop_items(&list, &Looping::default()), ["app#1", "app#2"]);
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
