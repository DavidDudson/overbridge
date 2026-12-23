//! Which changes between two sidebar reads are worth a notice. Pure: the controller owns the [`States`].

use std::collections::{HashMap, HashSet};

use ob_gui_api::{Notice, NoticeKind};
use ob_proto::gui::{Sidebar, SidebarRow};
use ob_state::{Block, Group};

/// The headline of a workspace whose PR can be merged; its group is shared with a local review to read.
const MERGEABLE: &str = "ready.mergeable";
const GO_THERE: &str = "Go there";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    Post(Notice),
    /// What the notice of this workspace said no longer holds.
    Clear(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Working,
    Checks,
    Rest,
    Ready,
    NeedsYou,
    Frozen,
}

/// None for a row that does not say: no group, or one this build does not know.
fn state_of(row: &SidebarRow) -> Option<State> {
    let group = row.group.as_deref().and_then(Group::from_key)?;
    let mergeable = row
        .state
        .as_ref()
        .is_some_and(|card| card.headline.key == MERGEABLE);

    Some(if group == Group::Iceboxed {
        State::Frozen
    } else if group == Group::ReviewReady && mergeable {
        State::Ready
    } else if group.block() == Block::NeedsYou {
        State::NeedsYou
    } else if group == Group::Working {
        State::Working
    } else if group == Group::WaitingOnChecks {
        State::Checks
    } else {
        State::Rest
    })
}

fn notice(row: &SidebarRow, kind: NoticeKind, what: &str, detail: String) -> Notice {
    let name = row.item.as_deref().unwrap_or(&row.ws);

    Notice {
        kind,
        title: format!("{name} {what}"),
        detail,
        action: Some(GO_THERE.to_owned()),
        target: Some(row.ws.clone()),
    }
}

fn title_of(row: &SidebarRow) -> String {
    row.title.clone().unwrap_or_else(|| row.ws.clone())
}

/// The longest waiting question, else the headline in words.
fn ask_of(row: &SidebarRow) -> String {
    let Some(card) = &row.state else {
        return title_of(row);
    };

    card.pending
        .iter()
        .filter_map(|item| Some((item.since, item.detail.as_ref()?)))
        .min_by_key(|(since, _)| *since)
        .map_or_else(|| card.headline.text.clone(), |(_, detail)| detail.clone())
}

fn change(from: State, to: State, row: &SidebarRow) -> Option<Change> {
    let post = |kind, what, detail| Some(Change::Post(notice(row, kind, what, detail)));

    match (from, to) {
        _ if from == to => None,
        (State::Frozen, _) => None,
        (_, State::Ready) => post(NoticeKind::Done, "is ready to merge", title_of(row)),
        (_, State::NeedsYou) => post(NoticeKind::NeedsYou, "needs you", ask_of(row)),
        (State::Working, State::Rest) => post(NoticeKind::Done, "finished", title_of(row)),
        (State::NeedsYou | State::Ready, _) | (_, State::Frozen) => {
            Some(Change::Clear(row.ws.clone()))
        }
        _ => None,
    }
}

/// The last state each workspace was seen in. A read that says nothing of one keeps what it had, so a partial read
/// after a server restart posts nothing that had not changed.
#[derive(Debug, Default)]
pub(crate) struct States(HashMap<String, State>);

impl States {
    /// Takes in a read and returns what changed since the one before. A workspace seen for the first time posts nothing.
    pub(crate) fn take_in(&mut self, sidebar: &Sidebar) -> Vec<Change> {
        let listed: HashSet<&str> = sidebar
            .workspaces
            .iter()
            .map(|row| row.ws.as_str())
            .collect();
        let mut changes: Vec<Change> = self
            .0
            .iter()
            .filter(|(ws, state)| {
                matches!(state, State::NeedsYou | State::Ready) && !listed.contains(ws.as_str())
            })
            .map(|(ws, _)| Change::Clear(ws.clone()))
            .collect();

        for row in &sidebar.workspaces {
            let Some(to) = state_of(row) else {
                continue;
            };
            let from = self.0.insert(row.ws.clone(), to);
            changes.extend(from.and_then(|from| change(from, to, row)));
        }

        changes
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::NoticeKind;
    use ob_proto::gui::Sidebar;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::{Change, States};

    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");

    /// The fixture's first row as workspace `a`, item `#1`, in `group` with `headline`.
    fn read(rows: &[(&str, &str)]) -> Result<Sidebar, serde_json::Error> {
        let mut body: Value = serde_json::from_str(SIDEBAR)?;
        let row = body["workspaces"][0].clone();
        body["workspaces"] = rows
            .iter()
            .map(|(group, headline)| {
                let mut row = row.clone();
                row["ws"] = json!("a");
                row["item"] = json!("#1");
                row["title"] = json!("add x");
                row["group"] = json!(group);
                row["state"] = json!({
                    "headline": {"key": headline, "class": "c", "glyph": "g", "color": "c", "text": "the headline"},
                    "chips": [],
                    "pending": [],
                });
                row
            })
            .collect();
        serde_json::from_value(body)
    }

    fn told(changes: &[Change]) -> Vec<(Option<NoticeKind>, &str, &str)> {
        changes
            .iter()
            .map(|change| match change {
                Change::Post(notice) => (
                    Some(notice.kind),
                    notice.title.as_str(),
                    notice.detail.as_str(),
                ),
                Change::Clear(ws) => (None, ws.as_str(), ""),
            })
            .collect()
    }

    #[test]
    fn only_a_change_worth_telling_is_told() -> Result<(), serde_json::Error> {
        const WORKING: (&str, &str) = ("working", "run.working");
        const CHECKS: (&str, &str) = ("waiting-on-checks", "wait.check");
        const IDLE: (&str, &str) = ("idle", "rest.idle");
        const OTHERS: (&str, &str) = ("waiting-on-others", "wait.reviewer");
        const MERGED: (&str, &str) = ("done", "rest.merged");
        const ASKS: (&str, &str) = ("waiting-for-input", "pending.question");
        const CI: (&str, &str) = ("ci-failing", "failure.ci");
        const REVIEW: (&str, &str) = ("review-ready", "pending.review");
        const MERGEABLE: (&str, &str) = ("review-ready", "ready.mergeable");
        const FROZEN: (&str, &str) = ("iceboxed", "rest.paused");
        const UNKNOWN: (&str, &str) = ("a-later-group", "x");
        let finished = (Some(NoticeKind::Done), "#1 finished", "add x");
        let ready = (Some(NoticeKind::Done), "#1 is ready to merge", "add x");
        let needs = (Some(NoticeKind::NeedsYou), "#1 needs you", "the headline");
        let clear = (None, "a", "");

        for (from, to, want) in [
            (WORKING, IDLE, Some(finished)),
            (WORKING, OTHERS, Some(finished)),
            (WORKING, MERGED, Some(finished)),
            (WORKING, CHECKS, None),
            (CHECKS, IDLE, None),
            (WORKING, ASKS, Some(needs)),
            (IDLE, CI, Some(needs)),
            (WORKING, REVIEW, Some(needs)),
            (MERGEABLE, ASKS, Some(needs)),
            (ASKS, CI, None),
            (OTHERS, MERGEABLE, Some(ready)),
            (REVIEW, MERGEABLE, Some(ready)),
            (ASKS, WORKING, Some(clear)),
            (MERGEABLE, MERGED, Some(clear)),
            (ASKS, FROZEN, Some(clear)),
            (FROZEN, ASKS, None),
            (IDLE, WORKING, None),
            (WORKING, UNKNOWN, None),
        ] {
            let mut states = States::default();
            assert_eq!(states.take_in(&read(&[from])?), []);

            assert_eq!(
                told(&states.take_in(&read(&[to])?)),
                Vec::from_iter(want),
                "{from:?} to {to:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_workspace_missing_from_a_read_is_cleared_and_returns_in_silence()
    -> Result<(), serde_json::Error> {
        let asks = read(&[("waiting-for-input", "pending.question")])?;
        let mut states = States::default();
        assert_eq!(states.take_in(&asks), []);
        assert_eq!(states.take_in(&asks), []);

        assert_eq!(states.take_in(&read(&[])?), [Change::Clear("a".to_owned())]);
        assert_eq!(states.take_in(&asks), []);
        Ok(())
    }
}
