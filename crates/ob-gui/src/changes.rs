//! Which changes between two sidebar reads are worth a notice. Pure: the controller owns the [`States`].

use std::collections::{HashMap, HashSet};

use ob_gui_api::{Notice, NoticeKind};
use ob_proto::gui::{Sidebar, SidebarRow};
use ob_state::{Block, Group};

/// The headlines of CI queued or running: the agent is parked on checks, whatever group that sorts into.
const ON_CI: [&str; 2] = ["wait.ci", "run.ci"];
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
    BurningTokens,
    Checks,
    Rest,
    Ready,
    /// The group says why, so a new reason is a change.
    NeedsYou(Group),
    Frozen,
}

/// None for a row that does not say: no group, or one this build does not know.
fn state_of(row: &SidebarRow) -> Option<State> {
    let group = row.group.as_deref().and_then(Group::from_key)?;
    let headline = row.state.as_ref().map(|card| card.headline.key.as_str());
    let mergeable = headline == Some(MERGEABLE);
    let on_ci = headline.is_some_and(|key| ON_CI.contains(&key));

    Some(if group == Group::Iceboxed {
        State::Frozen
    } else if group == Group::ReviewReady && mergeable {
        State::Ready
    } else if group.block() == Block::NeedsYou {
        State::NeedsYou(group)
    } else if group == Group::WaitingOnChecks || on_ci {
        State::Checks
    } else if group == Group::BurningTokens {
        State::BurningTokens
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

/// The pending kinds that put a workspace in `group`.
fn kinds_of(group: Group) -> &'static [&'static str] {
    if group == Group::CommentProposals {
        &["comment-approval"]
    } else if group == Group::WaitingForInput {
        &["permission", "question"]
    } else if group == Group::PlanToApprove {
        &["plan-approval"]
    } else if group == Group::Requests {
        &["request"]
    } else if group == Group::Stuck {
        &["stuck-failure"]
    } else if group == Group::ReviewReady {
        &["review-to-read"]
    } else {
        &[]
    }
}

/// What the longest waiting item of `group` says, else the headline in words.
fn ask_of(row: &SidebarRow, group: Group) -> String {
    let Some(card) = &row.state else {
        return title_of(row);
    };

    card.pending
        .iter()
        .filter(|item| kinds_of(group).contains(&item.kind.as_str()))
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
        (_, State::NeedsYou(group)) => post(NoticeKind::NeedsYou, "needs you", ask_of(row, group)),
        (State::BurningTokens, State::Rest) => post(NoticeKind::Done, "finished", title_of(row)),
        (State::NeedsYou(_) | State::Ready, _) | (_, State::Frozen) => {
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
        // A removed workspace must not leave a notice behind, nor its state to one later made under its name. What waits
        // on the user is kept, so a partial read cannot post it again.
        let mut changes = Vec::new();
        self.0.retain(|ws, state| {
            if listed.contains(ws.as_str()) {
                return true;
            }
            let waits = matches!(state, State::NeedsYou(_) | State::Ready);
            if waits {
                changes.push(Change::Clear(ws.clone()));
            }
            waits
        });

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
        const BURNING: (&str, &str) = ("burning-tokens", "run.working");
        const CHECKS: (&str, &str) = ("waiting-on-checks", "wait.check");
        const IDLE: (&str, &str) = ("idle", "rest.idle");
        const OTHERS: (&str, &str) = ("waiting-on-others", "wait.reviewer");
        const MERGED: (&str, &str) = ("done", "rest.merged");
        const CI_QUEUED: (&str, &str) = ("waiting-on-others", "wait.ci");
        const CI_RUNNING: (&str, &str) = ("waiting-on-checks", "run.ci");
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
            (BURNING, IDLE, Some(finished)),
            (BURNING, OTHERS, Some(finished)),
            (BURNING, MERGED, Some(finished)),
            (BURNING, CHECKS, None),
            (CHECKS, IDLE, None),
            (BURNING, CI_QUEUED, None),
            (CI_RUNNING, IDLE, None),
            (BURNING, ASKS, Some(needs)),
            (IDLE, CI, Some(needs)),
            (BURNING, REVIEW, Some(needs)),
            (MERGEABLE, ASKS, Some(needs)),
            (ASKS, CI, Some(needs)),
            (REVIEW, ASKS, Some(needs)),
            (OTHERS, MERGEABLE, Some(ready)),
            (REVIEW, MERGEABLE, Some(ready)),
            (ASKS, BURNING, Some(clear)),
            (MERGEABLE, MERGED, Some(clear)),
            (ASKS, FROZEN, Some(clear)),
            (FROZEN, ASKS, None),
            (IDLE, BURNING, None),
            (BURNING, UNKNOWN, None),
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
    fn a_needs_you_notice_says_what_its_own_group_waits_on() -> Result<(), serde_json::Error> {
        let mut states = States::default();
        states.take_in(&read(&[("burning-tokens", "run.working")])?);
        let mut asks = read(&[("waiting-for-input", "pending.question")])?;
        let pending = json!([
            {"kind": "stuck-failure", "count": 1, "since": 1, "detail": "an old failure"},
            {"kind": "question", "count": 1, "since": 2, "detail": null},
            {"kind": "permission", "count": 1, "since": 3, "detail": "run make?"},
        ]);
        for row in &mut asks.workspaces {
            if let Some(card) = &mut row.state {
                card.pending = serde_json::from_value(pending.clone())?;
            }
        }

        assert_eq!(
            told(&states.take_in(&asks)),
            [(Some(NoticeKind::NeedsYou), "#1 needs you", "run make?")]
        );
        Ok(())
    }

    #[test]
    fn a_workspace_made_again_under_a_removed_name_is_a_first_sight()
    -> Result<(), serde_json::Error> {
        let mut states = States::default();
        states.take_in(&read(&[("burning-tokens", "run.working")])?);
        states.take_in(&read(&[])?);

        assert_eq!(states.take_in(&read(&[("idle", "rest.idle")])?), []);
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
