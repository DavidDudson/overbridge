//! Labels, glyphs and colours as data.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The priority class of a card item; a lower class leads the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Class {
    /// Waits on the user.
    Pending,
    /// Failing with nobody on it.
    Failure,
    /// Something is running.
    Running,
    /// Waits on a queue, a runner or a reviewer.
    Waiting,
    /// At rest.
    Rest,
}

impl Class {
    /// The class as the view-model writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Failure => "failure",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Rest => "rest",
        }
    }
}

/// How one kind of card item looks. A row's position in the registry is its rank inside its class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub key: String,
    pub class: Class,
    /// The glyph's name in the pane icon table (a Nerd Font glyph, never an emoji).
    pub glyph: String,
    /// The colour's name.
    pub color: String,
    /// The text; `{count}` and `{s}` (an "s" unless the count is 1) are filled in. A detail follows as ` · detail`.
    pub label: String,
}

/// A user's change to one row; unset fields keep the default.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct Override {
    /// The row to change.
    pub key: String,
    /// A new label.
    pub label: Option<String>,
    /// A new glyph name.
    pub glyph: Option<String>,
    /// A new colour name.
    pub color: Option<String>,
}

/// (key, class, glyph, colour, label), in rank order within each class. Adding a state is adding a row.
const DEFAULTS: &[(&str, Class, &str, &str, &str)] = &[
    (
        "pending.login",
        Class::Pending,
        "Hand",
        "red",
        "login expired",
    ),
    (
        "pending.permission",
        Class::Pending,
        "Hand",
        "yellow",
        "permission needed",
    ),
    (
        "pending.question",
        Class::Pending,
        "Question",
        "yellow",
        "question for you",
    ),
    (
        "pending.plan",
        Class::Pending,
        "Hand",
        "yellow",
        "plan to approve",
    ),
    (
        "pending.request",
        Class::Pending,
        "Bell",
        "yellow",
        "{count} request{s} to answer",
    ),
    (
        "pending.comments",
        Class::Pending,
        "Comments",
        "yellow",
        "{count} comment{s} to approve",
    ),
    (
        "pending.review",
        Class::Pending,
        "Diff",
        "purple",
        "review ready to read",
    ),
    ("pending.stuck", Class::Pending, "Hand", "red", "stuck"),
    (
        "failure.unsaved",
        Class::Failure,
        "Alert",
        "red",
        "ended · unsaved work",
    ),
    (
        "failure.conflict",
        Class::Failure,
        "Alert",
        "red",
        "conflict",
    ),
    ("failure.ci", Class::Failure, "Fail", "red", "CI failed"),
    (
        "failure.changes",
        Class::Failure,
        "Alert",
        "yellow",
        "changes requested",
    ),
    ("run.working", Class::Running, "Cog", "blue", "working"),
    (
        "run.background",
        Class::Running,
        "HourglassDone",
        "cyan",
        "background tasks",
    ),
    (
        "run.check",
        Class::Running,
        "PlayCircle",
        "blue",
        "waiting on checks",
    ),
    ("run.ci", Class::Running, "Pending", "yellow", "CI running"),
    ("run.review", Class::Running, "Review", "blue", "mob review"),
    (
        "fixing.check",
        Class::Running,
        "Alert",
        "yellow",
        "check failing",
    ),
    ("fixing.ci", Class::Running, "Alert", "yellow", "CI failing"),
    (
        "fixing.conflict",
        Class::Running,
        "Alert",
        "yellow",
        "conflict",
    ),
    (
        "fixing.changes",
        Class::Running,
        "Alert",
        "yellow",
        "changes requested",
    ),
    (
        "wait.check",
        Class::Waiting,
        "Hourglass",
        "grey",
        "check queued",
    ),
    ("wait.ci", Class::Waiting, "Queue", "grey", "CI queued"),
    (
        "wait.reviewer",
        Class::Waiting,
        "Review",
        "cyan",
        "awaiting reviewer",
    ),
    (
        "wait.merge-queue",
        Class::Waiting,
        "Queue",
        "cyan",
        "in the merge queue",
    ),
    ("ready.mergeable", Class::Waiting, "Ok", "cyan", "mergeable"),
    ("wait.draft", Class::Waiting, "Edit", "grey", "draft PR"),
    ("rest.merged", Class::Rest, "Merged", "purple", "merged"),
    ("rest.closed", Class::Rest, "Limited", "grey", "PR closed"),
    ("rest.watching", Class::Rest, "Watching", "cyan", "watching"),
    ("rest.paused", Class::Rest, "Muted", "grey", "watch paused"),
    ("rest.idle", Class::Rest, "Idle", "grey", "agent idle"),
    ("rest.ended", Class::Rest, "Off", "grey", "session ended"),
    (
        "rest.nosession",
        Class::Rest,
        "Unknown",
        "grey",
        "no session",
    ),
    (
        "rest.changes",
        Class::Rest,
        "Alert",
        "yellow",
        "changes requested",
    ),
    ("rest.ci-green", Class::Rest, "Ok", "green", "CI green"),
    ("rest.approved", Class::Rest, "Ok", "green", "approved"),
    (
        "rest.layers",
        Class::Rest,
        "BranchSync",
        "grey",
        "{count} layer{s} open",
    ),
];

/// Every card item's look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    rows: Vec<Row>,
}

impl Default for Registry {
    fn default() -> Self {
        let rows = DEFAULTS
            .iter()
            .map(|(key, class, glyph, color, label)| Row {
                key: (*key).to_owned(),
                class: *class,
                glyph: (*glyph).to_owned(),
                color: (*color).to_owned(),
                label: (*label).to_owned(),
            })
            .collect();

        Self { rows }
    }
}

impl Registry {
    /// Apply `overrides`; the keys that name no row are returned and changed nothing.
    pub fn apply(&mut self, overrides: &[Override]) -> Vec<String> {
        let mut unknown = Vec::new();

        for change in overrides {
            let Some(row) = self.rows.iter_mut().find(|row| row.key == change.key) else {
                unknown.push(change.key.clone());
                continue;
            };

            if let Some(label) = &change.label {
                row.label.clone_from(label);
            }
            if let Some(glyph) = &change.glyph {
                row.glyph.clone_from(glyph);
            }
            if let Some(color) = &change.color {
                row.color.clone_from(color);
            }
        }

        unknown
    }

    /// The rows in rank order.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The row of `key` and its position, which ranks it.
    pub(crate) fn find(&self, key: &str) -> Option<(usize, &Row)> {
        self.rows.iter().enumerate().find(|(_, row)| row.key == key)
    }
}
