//! What one poll makes of a card (`withFinish`, `withCounts`, `withWaitingGlyph` and the merge in `gather` of `src/sidebar.ts`).

use ob_proto::gui::StateCard;

use crate::entry::{Counts, Entry, Finish, Progress, Section};
use crate::lane::wants_you;

/// The glyph of a stopped agent that stalled with work left.
const STALLED_GLYPH: &str = "\u{f0e47}";
/// The glyph of a watched workspace whose agent is at rest.
const WATCHING_GLYPH: &str = "\u{f06d0}";
/// The glyph of a card that waits on a check.
const WAITING_GLYPH: &str = "\u{f051f}";
/// What a card that asks nothing counts as.
const STALLED_KIND: &str = "stalled";
const JOINT: &str = " · ";

/// What a headline asks of you, in a word, for the Orchestrator's per-kind counters.
const ASKS: [(&str, &str); 11] = [
    ("pending.permission", "permission"),
    ("pending.question", "question"),
    ("pending.plan", "plan"),
    ("pending.request", "request"),
    ("pending.comments", "comments"),
    ("pending.review", "review"),
    ("pending.stuck", "stuck"),
    ("failure.unsaved", "unsaved"),
    ("failure.conflict", "conflict"),
    ("failure.ci", "CI"),
    ("failure.changes", "changes"),
];

/// What one poll learned of a card beyond the list: the server's card and its bar, the finish verdict and what the reaper said.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts<'a> {
    pub card: Option<&'a StateCard>,
    pub progress: Option<&'a Progress>,
    pub finish: Option<Finish>,
    /// Why the auto-remove failed; an empty text counts as none.
    pub fault: Option<&'a str>,
    pub unsaved: bool,
}

/// `entry` with its finish verdict and the glyph it gives: stalled, watched at rest, else the agent state's own. Work left
/// is no stall while checks are pending or a local review waits.
#[must_use]
pub fn with_finish(mut judged: Entry, finish: Option<Finish>) -> Entry {
    let watching = judged.section == Section::Watching;
    // work waiting for a local review is meant to be unpushed, so it is no stall either
    let expected = judged.checks.is_some() || judged.section == Section::LocalReview;
    let finish = finish.filter(|found| !(expected && *found == Finish::Stalled));
    let stalled =
        finish == Some(Finish::Stalled) && judged.state == Some(ob_proto::agent::AgentState::Done);

    if finish.is_some() {
        judged.finish = finish;
    }

    // a watched workspace that stopped with work left goes back with the rest
    if watching && stalled {
        judged.section = Section::Workspaces;
        STALLED_GLYPH.clone_into(&mut judged.glyph);
    } else if watching && crate::lane::is_resting(judged.state.as_ref()) {
        WATCHING_GLYPH.clone_into(&mut judged.glyph);
    } else if stalled {
        STALLED_GLYPH.clone_into(&mut judged.glyph);
    }

    judged
}

/// `entry` with the hourglass when it waits on a check.
#[must_use]
pub fn with_waiting_glyph(mut entry: Entry) -> Entry {
    if entry
        .card
        .as_ref()
        .is_some_and(|card| matches!(card.headline.key.as_str(), "wait.check" | "run.check"))
    {
        WAITING_GLYPH.clone_into(&mut entry.glyph);
    }

    entry
}

/// The tabs of the workspaces that have stopped, which the finish verdicts are read for.
#[must_use]
pub fn stopped_tabs(list: &[Entry]) -> Vec<String> {
    list.iter()
        .filter(|entry| {
            entry.section != Section::Orchestration
                && entry.state == Some(ob_proto::agent::AgentState::Done)
                && entry.fault.as_deref().is_none_or(str::is_empty)
        })
        .map(|entry| entry.tab.clone())
        .collect()
}

/// `raw` with what the poll learned: the card, its bar, the task text, the finish verdict, the reaper's fault or unsaved mark, then the waiting glyph.
#[must_use]
pub fn settle(raw: &Entry, facts: &Facts<'_>) -> Entry {
    let mut entry = raw.clone();

    if let Some(card) = facts.card {
        entry.card = Some(card.clone());
    }

    if let Some(progress) = facts.progress {
        entry.progress = Some(progress.clone());
    }

    if entry.task.is_none() {
        let task = [
            facts.progress.map(|progress| progress.text.as_str()),
            raw.local_note.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(JOINT);

        entry.task = Some(task).filter(|task| !task.is_empty());
    }

    let mut judged = with_finish(entry, facts.finish);

    if let Some(fault) = facts.fault.filter(|fault| !fault.is_empty()) {
        judged.fault = Some(fault.to_owned());
    } else if facts.unsaved {
        judged.marks.unsaved = true;
    }

    with_waiting_glyph(judged)
}

/// Each kind of ask among the workspaces that want you, with how many, most first.
fn ask_kinds(wanting: &[&Entry]) -> Vec<(String, u64)> {
    let mut kinds: Vec<(String, u64)> = Vec::new();

    for entry in wanting {
        let key = entry
            .card
            .as_ref()
            .map_or("", |card| card.headline.key.as_str());
        let kind = ASKS
            .iter()
            .find_map(|(asked, word)| (*asked == key).then_some(*word))
            .unwrap_or(STALLED_KIND);

        match kinds.iter_mut().find(|(seen, _)| seen == kind) {
            Some((_, count)) => *count = count.saturating_add(1),
            None => kinds.push((kind.to_owned(), 1)),
        }
    }

    kinds.sort_by_key(|kind| std::cmp::Reverse(kind.1));
    kinds
}

/// The Orchestrator's card with its watched and needs-you counts. `orchestrator` says whether a tab is the Orchestrator's, the
/// orchestration tab with an agent and no pane.
#[must_use]
pub fn with_counts(list: &[Entry], orchestrator: impl Fn(&str) -> bool) -> Vec<Entry> {
    let watching = list
        .iter()
        .filter(|entry| entry.section == Section::Watching)
        .count();
    let wanting: Vec<&Entry> = list
        .iter()
        .filter(|entry| entry.section != Section::Orchestration && wants_you(entry))
        .collect();
    let counts = Counts {
        watching: u64::try_from(watching).unwrap_or(u64::MAX),
        needs_you: u64::try_from(wanting.len()).unwrap_or(u64::MAX),
        kinds: ask_kinds(&wanting),
    };

    list.iter()
        .map(|entry| {
            let mut entry = entry.clone();

            if entry.section == Section::Orchestration && orchestrator(&entry.tab) {
                entry.counts = Some(counts.clone());
            }

            entry
        })
        .collect()
}
