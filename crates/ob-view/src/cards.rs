//! What obd and the pane both read of a served card: its progress, its pending proposals and what a decorator is given.

use std::collections::BTreeSet;

use ob_proto::gui::{AgentState, Sidebar, SidebarRow, StateCard};
use ob_state::{Group, Stage, natural};
use ob_termtext::Color;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One cell of the progress bar: its glyph and the name of its colour.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BarCell {
    pub glyph: String,
    pub color: String,
}

/// Where a workspace is in its lifecycle, as the card draws it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct Progress {
    /// The stage the bar is at, such as `check-fix`.
    pub current: String,
    /// What the stage asks of the workspace, in a few words.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub mergeable: bool,
    #[serde(default)]
    pub bar: Vec<BarCell>,
    /// One state per stage in lifecycle order, as the card sent them; set by `progress_of_card`, never read from an entry's JSON.
    #[serde(skip_deserializing)]
    pub cells: Vec<String>,
}

/// The progress the server sent with `card`, as the sidebar draws it; none when it sent none. A colour this build has no name for is grey.
#[must_use]
pub fn progress_of_card(card: &StateCard) -> Option<Progress> {
    let sent = card.progress.as_ref()?;
    let bar = sent
        .bar
        .iter()
        .map(|cell| BarCell {
            glyph: cell.glyph.clone(),
            color: Color::from_name(&cell.color)
                .map_or("grey", |_| cell.color.as_str())
                .to_owned(),
        })
        .collect();

    Some(Progress {
        current: sent.current.clone(),
        text: sent.text.clone(),
        mergeable: sent.mergeable,
        bar,
        cells: sent.cells.clone(),
    })
}

/// The state of `stage`'s cell, none for a stage the bar has no cell for.
#[must_use]
pub fn cell_of<'a>(progress: &'a Progress, stage: &str) -> Option<&'a str> {
    let at = Stage::ALL.iter().position(|each| {
        serde_json::to_value(each).is_ok_and(|name| name.as_str() == Some(stage))
    })?;

    progress.cells.get(at).map(String::as_str)
}

/// One claimed repo of a workspace, as a decorator sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InputRepo {
    pub repo: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
}

/// One workspace, as a decorator sees it: what its card already shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InputRow {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane: Option<String>,
    pub repos: Vec<InputRepo>,
}

/// What a decorator is given: the workspace cards of the server's sidebar view it sees, by name.
///
/// Review environments, iceboxed workspaces and the names in `unseen` (admin workspaces, removals) are left out.
#[must_use]
pub fn decor_input(
    view: &Sidebar,
    unseen: &BTreeSet<String>,
    waiting: &BTreeSet<String>,
) -> Vec<InputRow> {
    let mut rows: Vec<InputRow> = view
        .workspaces
        .iter()
        .filter(|row| !row.review && !row.iceboxed && !unseen.contains(&row.ws))
        .map(|row| input_row(row, waiting.contains(&row.ws)))
        .collect();

    rows.sort_by(|left, right| natural::compare(&left.name, &right.name));
    rows
}

fn input_row(row: &SidebarRow, proposals: bool) -> InputRow {
    let mut repos: Vec<InputRepo> = row
        .repos
        .iter()
        .map(|claim| InputRepo {
            repo: claim.repo.clone(),
            branch: claim.branch.clone().filter(|branch| !branch.is_empty()),
            pr: claim.pr,
        })
        .collect();

    repos.sort_by(|left, right| natural::compare(&left.repo, &right.repo));

    let item = row.item.clone().filter(|item| !item.is_empty());
    let name = row.title.clone().unwrap_or_else(|| row.ws.clone());
    let state = if proposals {
        AgentState::Waiting
    } else {
        row.agent.state
    };

    InputRow {
        name: row.ws.clone(),
        title: item
            .as_ref()
            .map_or_else(|| name.clone(), |id| format!("{id}: {name}")),
        item,
        agent: (state != AgentState::Empty)
            .then(|| serde_json::to_value(state).ok())
            .flatten()
            .and_then(|value| value.as_str().map(str::to_owned)),
        lane: row
            .group
            .as_deref()
            .and_then(Group::from_key)
            .map(|group| decorator_lane(group).to_owned()),
        repos,
    }
}

/// The `lane` a decorator is given for a card of `group`.
#[must_use]
pub fn decorator_lane(group: Group) -> &'static str {
    [
        (Group::BurningTokens, "Burning Tokens"),
        (Group::WaitingForInput, "Waiting for input"),
    ]
    .into_iter()
    .find(|(named, _)| *named == group)
    .map_or_else(|| group.label(), |(_, name)| name)
}

fn has_text(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).is_some_and(Value::is_string)
}

fn has_number(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).is_some_and(Value::is_number)
}

/// Whether `value` is a stored proposal: every field present and of the right kind.
fn is_proposal(value: &Value) -> bool {
    value.as_object().is_some_and(|map| {
        let word = |key: &str, words: &[&str]| {
            map.get(key)
                .and_then(Value::as_str)
                .is_some_and(|text| words.contains(&text))
        };

        has_number(map, "id")
            && has_text(map, "dir")
            && has_text(map, "file")
            && word(
                "kind",
                &[
                    "rules", "docs", "markdown", "comments", "code", "other", "reply",
                ],
            )
            && has_text(map, "why")
            && has_text(map, "diff")
            && word(
                "status",
                &["pending", "approved", "denied", "changed", "edited"],
            )
            && has_number(map, "rev")
    })
}

/// How many proposals of a workspace's batch wait for the user's decision.
#[must_use]
pub fn pending_proposals(batch: &Value) -> usize {
    let Some(map) = batch
        .as_object()
        .filter(|map| map.get("v").and_then(Value::as_f64) == Some(1.0))
    else {
        return 0;
    };

    map.get("proposals")
        .and_then(Value::as_array)
        .map_or(0, |all| {
            all.iter()
                .filter(|proposal| {
                    is_proposal(proposal)
                        && proposal.get("status").and_then(Value::as_str) == Some("pending")
                })
                .count()
        })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn card(progress: &Value) -> StateCard {
        serde_json::from_value(json!({ "headline": { "key": "k", "class": "rest", "glyph": "g", "color": "grey", "text": "t" }, "chips": [], "pending": [], "progress": progress })).expect("card")
    }

    #[test]
    fn the_sent_bar_is_kept_with_unknown_colours_grey() {
        let sent = json!({ "cells": [], "current": "check-fix", "mergeable": false, "closed": false, "text": "check fixes", "bar": [{ "glyph": "a", "color": "green" }, { "glyph": "b", "color": "mauve" }] });
        let got = progress_of_card(&card(&sent)).expect("progress");

        assert_eq!(
            got,
            Progress {
                current: "check-fix".to_owned(),
                text: "check fixes".to_owned(),
                mergeable: false,
                cells: Vec::new(),
                bar: vec![
                    BarCell {
                        glyph: "a".to_owned(),
                        color: "green".to_owned()
                    },
                    BarCell {
                        glyph: "b".to_owned(),
                        color: "grey".to_owned()
                    }
                ]
            }
        );
    }
}
