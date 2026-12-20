//! The Pull Requests pane's keys (`src/prlist-run.ts`): how the two tables share the height, where the cursor goes across
//! them, and what a panel key or a watch key does to a row. Pure: a key returns the step the host carries out.

use crate::row::PrRow;
use crate::stage::{PrAction, actions_of};
use crate::ui::WatchMark;

/// One of the pane's two tables: my PRs above the reviews asked of me.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    Prs,
    Reviews,
}

/// A value for each table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub prs: usize,
    pub reviews: usize,
}

impl Pair {
    const fn of(self, table: Table) -> usize {
        match self {
            Self { prs, .. } if matches!(table, Table::Prs) => prs,
            Self { reviews, .. } => reviews,
        }
    }
}

/// A key that moves the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Down,
    Up,
    Top,
    Bottom,
}

/// Which table has the cursor, and its row there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub focus: Table,
    pub selected: usize,
}

/// The lines of `total` each table gets, top first.
///
/// Both fit: the PRs take what they need and the reviews the rest.
/// Otherwise a table that needs less than half keeps what it needs and the other takes what is left; else they split it.
/// A pane too short for both frames shows only the `focus` table.
#[must_use]
pub const fn split_height(total: usize, need: Pair, min: Pair, focus: Table) -> (usize, usize) {
    if total < min.prs.saturating_add(min.reviews) {
        return match focus {
            Table::Prs => (total, 0),
            Table::Reviews => (0, total),
        };
    }

    let half = total / 2;
    let prs = if need.prs.saturating_add(need.reviews) <= total || need.prs <= half {
        need.prs
    } else if need.reviews <= total.saturating_sub(half) {
        total.saturating_sub(need.reviews)
    } else {
        half
    };
    let room = total.saturating_sub(min.reviews);
    let capped = if prs < room { prs } else { room };
    let top = if min.prs > capped { min.prs } else { capped };

    (top, total.saturating_sub(top))
}

const fn last_of(length: usize) -> usize {
    length.saturating_sub(1)
}

/// Where the cursor goes for a move key: within the focused table, then over its edge into the other one.
#[must_use]
pub const fn move_across(nav: Nav, focus: Table, selected: usize, lengths: Pair) -> Cursor {
    match (nav, focus) {
        (Nav::Down, Table::Prs) if selected >= last_of(lengths.prs) && lengths.reviews > 0 => {
            return Cursor {
                focus: Table::Reviews,
                selected: 0,
            };
        }
        (Nav::Up, Table::Reviews) if selected == 0 && lengths.prs > 0 => {
            return Cursor {
                focus: Table::Prs,
                selected: last_of(lengths.prs),
            };
        }
        (Nav::Top, _) if lengths.prs > 0 => {
            return Cursor {
                focus: Table::Prs,
                selected: 0,
            };
        }
        (Nav::Bottom, _) if lengths.reviews > 0 => {
            return Cursor {
                focus: Table::Reviews,
                selected: last_of(lengths.reviews),
            };
        }
        _ => {}
    }

    let last = last_of(focus_len(lengths, focus));
    let next = match nav {
        Nav::Down if selected.saturating_add(1) < last => selected.saturating_add(1),
        Nav::Down | Nav::Bottom => last,
        Nav::Up => selected.saturating_sub(1),
        Nav::Top => 0,
    };

    Cursor {
        focus,
        selected: next,
    }
}

const fn focus_len(lengths: Pair, focus: Table) -> usize {
    lengths.of(focus)
}

/// An action waiting for its confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub action: PrAction,
    pub row: PrRow,
}

/// What one key did to the panel's actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyStep {
    /// What waits for a confirmation after this key.
    pub pending: Option<Pending>,
    /// The action to run now.
    pub run: Option<Pending>,
    pub message: Option<String>,
    /// Whether the key meant something to the panel; an unhandled key falls through to the pane's own keys.
    pub handled: bool,
}

impl KeyStep {
    fn say(message: &str) -> Self {
        Self {
            pending: None,
            run: None,
            message: Some(message.to_owned()),
            handled: true,
        }
    }
}

/// The footer text while a merge waits for its confirmation.
fn confirm_prompt(row: &PrRow) -> String {
    format!(
        "merge {}#{}? y/enter to confirm, any other key cancels",
        row.repo, row.number
    )
}

/// The key's panel action for `row` (`m`, `y`, `u`, `R`, `A`), when the row's stage allows it.
#[must_use]
pub fn action_for_key(key: &str, row: Option<&PrRow>) -> Option<PrAction> {
    let row = row.filter(|row| !PrRow::flag(row.merged))?;

    actions_of(row)
        .into_iter()
        .find(|action| action.key().0 == key)
}

/// One key of the panel's actions.
///
/// A merge asks first (`y` or enter confirms, any other key cancels) and acts on the row
/// as the list holds it then (`current`), so a PR that has since moved, or lost the stage that allows the action, is not touched.
#[must_use]
pub fn key_step(
    pending: Option<&Pending>,
    key: &str,
    chosen: Option<&PrRow>,
    busy: bool,
    current: &dyn Fn(&str) -> Option<PrRow>,
) -> KeyStep {
    if let Some(waiting) = pending {
        if key != "y" && key != "enter" {
            return KeyStep::say("cancelled");
        }

        let Some(row) =
            current(&waiting.row.url).filter(|row| actions_of(row).contains(&waiting.action))
        else {
            return KeyStep::say("the PR changed; not done");
        };

        if busy {
            return KeyStep::say("busy, try again");
        }

        return KeyStep {
            pending: None,
            run: Some(Pending {
                action: waiting.action,
                row,
            }),
            message: None,
            handled: true,
        };
    }

    let (Some(action), Some(row)) = (action_for_key(key, chosen), chosen) else {
        return KeyStep {
            pending: None,
            run: None,
            message: None,
            handled: false,
        };
    };

    if busy {
        return KeyStep::say("busy, try again");
    }

    let pick = Pending {
        action,
        row: row.clone(),
    };

    if action == PrAction::Merge {
        return KeyStep {
            pending: Some(pick),
            run: None,
            message: Some(confirm_prompt(row)),
            handled: true,
        };
    }

    KeyStep {
        pending: None,
        run: Some(pick),
        message: None,
        handled: true,
    }
}

/// What a watch key does to a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchStep {
    /// The `overbridge watch` arguments to run and the progress to show meanwhile.
    Run {
        args: Vec<String>,
        progress: String,
    },
    Message(String),
}

/// What a watch key (`w` pauses or resumes, `W` wakes) does to `row`; none for another key or a merged row.
#[must_use]
pub fn watch_key_step(
    key: &str,
    row: Option<&PrRow>,
    mark: Option<WatchMark>,
) -> Option<WatchStep> {
    let row = row.filter(|row| !PrRow::flag(row.merged))?;
    let reference = format!("{}#{}", row.repo, row.number);
    let run = |verb: &str, progress: &str| WatchStep::Run {
        args: vec!["watch".to_owned(), verb.to_owned(), reference.clone()],
        progress: progress.to_owned(),
    };

    match (key, mark) {
        ("w", _) => Some(run("toggle", "toggling watch on")),
        ("W", Some(_)) => Some(run("wake", "waking the workspace of")),
        ("W", None) => Some(WatchStep::Message(format!(
            "{reference} is not watched, so it has no workspace to wake"
        ))),
        _ => None,
    }
}
