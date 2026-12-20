//! What one input does to the list (`targetFor`, `stepFor`, `entryAt`, `commitDigit` of `src/sidebar.ts`).

use serde::Deserialize;

use crate::entry::Entry;
use crate::frame::CHROME_TOP;
use crate::help::HELP_HINT;
use crate::scroll::{pinned_count, pinned_rows_for};

/// The hint starts after the border's corner and dash; a space pads it on each side.
const HINT_START_COL: usize = 2;
const HINT_PAD: usize = 2;
/// The key that shows or hides the help panel.
const HELP_KEY: &str = "?";

/// Rows an Orchestration frame spends on its two borders.
const PINNED_BORDERS: usize = 2;

/// One key or click read from the terminal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Input {
    Key {
        key: String,
    },
    /// A left-button press at a 0-based cell.
    Click {
        col: usize,
        row: usize,
    },
}

/// Which way ← and → walk through the tabs visited from the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Travel {
    Back,
    Forward,
}

/// The list as the input sees it: the scroll offset, each entry's row height, the rows of the workspaces frame, and how many
/// entries are pinned (the Orchestration frame's).
#[derive(Debug, Clone, Copy)]
pub struct ListLayout<'a> {
    pub offset: usize,
    pub heights: &'a [usize],
    pub rows: usize,
    pub pinned: usize,
}

/// What one input does: a tab to go to, a way to travel through the history, and the digit held after it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Step {
    pub target: Option<usize>,
    pub travel: Option<Travel>,
    /// A digit waiting for a second one; empty for none.
    pub pending: String,
    /// A click hit this entry (the current one too): its Claude pane takes focus once the tab is shown.
    pub clicked: Option<usize>,
}

/// The entry index under screen row `row`, given each entry's row `heights` and a list drawn from row `top` for `rows` rows.
#[must_use]
pub fn entry_at(
    row: usize,
    offset: usize,
    heights: &[usize],
    rows: usize,
    top: usize,
) -> Option<usize> {
    let bottom = top.saturating_add(rows);
    let mut start = top;

    for (index, height) in heights.iter().enumerate().skip(offset) {
        let end = start.saturating_add(*height);

        if end > bottom {
            return None;
        }

        if row < end {
            return (row >= start).then_some(index);
        }

        start = end;
    }

    None
}

/// The entry index under a click on screen row `row`, in the Orchestration frame or the scrolled Workspaces one.
fn click_target(row: usize, layout: &ListLayout<'_>) -> Option<usize> {
    let pinned_rows = pinned_rows_for(layout.heights, layout.pinned);

    if row < pinned_rows {
        let pinned = layout
            .heights
            .get(..layout.pinned)
            .unwrap_or(layout.heights);

        return entry_at(
            row,
            0,
            pinned,
            pinned_rows.saturating_sub(PINNED_BORDERS),
            1,
        );
    }

    let rest = layout.heights.get(layout.pinned..).unwrap_or_default();
    let top = pinned_rows.saturating_add(CHROME_TOP);

    entry_at(row, layout.offset, rest, layout.rows, top)
        .map(|hit| hit.saturating_add(layout.pinned))
}

/// `target` when it is a real entry other than the current one.
fn in_range(target: Option<i64>, count: usize, current: i64) -> Option<usize> {
    target
        .filter(|&index| index != current)
        .and_then(|index| usize::try_from(index).ok())
        .filter(|&index| index < count)
}

/// Which tab an input asks for, as an index into the whole list; none for none or for the current one.
#[must_use]
pub fn target_for(input: &Input, current: i64, layout: &ListLayout<'_>) -> Option<usize> {
    let count = layout.heights.len();

    match input {
        Input::Click { row, .. } => {
            let hit = click_target(*row, layout).and_then(|index| i64::try_from(index).ok());

            in_range(hit, count, current)
        }
        Input::Key { key } => match key.as_str() {
            "up" | "k" => in_range(Some(current.saturating_sub(1)), count, current),
            "down" | "j" => in_range(Some(current.saturating_add(1)), count, current),
            _ => None,
        },
    }
}

fn travel_of(key: &str) -> Option<Travel> {
    match key {
        "left" | "h" => Some(Travel::Back),
        "right" | "l" => Some(Travel::Forward),
        _ => None,
    }
}

/// A digit key: held for a second digit when a two-digit number could start with it, else it picks that workspace.
fn digit_step(digit: u8, current: i64, layout: &ListLayout<'_>, pending: &str) -> Step {
    let count = layout.heights.len();
    let numbered = count.saturating_sub(layout.pinned);
    let base = i64::try_from(layout.pinned).unwrap_or(i64::MAX);
    let pick = |number: usize| -> Option<usize> {
        let number = i64::try_from(number).ok()?;

        in_range(
            Some(base.saturating_add(number).saturating_sub(1)),
            count,
            current,
        )
    };

    if let Ok(held) = pending.parse::<usize>() {
        let both = held.saturating_mul(10).saturating_add(usize::from(digit));
        let number = if both <= numbered { both } else { held };

        return Step {
            target: pick(number),
            ..Step::default()
        };
    }

    let held = usize::from(digit);

    if held == 0 {
        return Step::default();
    }

    if numbered >= held.saturating_mul(10) {
        return Step {
            pending: held.to_string(),
            ..Step::default()
        };
    }

    Step {
        target: if held <= numbered { pick(held) } else { None },
        ..Step::default()
    }
}

/// Like `target_for`, plus ←/`h` and →/`l` for the history and one- or two-digit workspace numbers.
///
/// Numbers count the workspaces only. A digit is held in `pending` only when a two-digit number could start with it; a second digit then picks that workspace,
/// falling back to the held digit's own when the number is past the end. Any other input drops a held digit.
#[must_use]
pub fn step_for(input: &Input, current: i64, layout: &ListLayout<'_>, pending: &str) -> Step {
    if let Input::Key { key } = input {
        if let [byte @ b'0'..=b'9'] = key.as_bytes() {
            return digit_step(byte.saturating_sub(b'0'), current, layout, pending);
        }

        if let Some(way) = travel_of(key) {
            return Step {
                travel: Some(way),
                ..Step::default()
            };
        }
    }

    if let Input::Click { row, .. } = input {
        let clicked = click_target(*row, layout);
        let hit = clicked.and_then(|index| i64::try_from(index).ok());

        return Step {
            target: in_range(hit, layout.heights.len(), current),
            clicked,
            ..Step::default()
        };
    }

    Step {
        target: target_for(input, current, layout),
        ..Step::default()
    }
}

/// The tab a digit held by `own`'s sidebar goes to once the wait runs out.
///
/// None when `focused` (the tab the multiplexer has focused
/// now) is another one, so leaving the tab some other way drops the digit instead of pulling you back.
#[must_use]
pub fn commit_digit(
    pending: &str,
    list: &[Entry],
    own: &str,
    focused: Option<&str>,
) -> Option<usize> {
    let number = pending
        .parse::<i64>()
        .ok()
        .filter(|_| focused == Some(own))?;
    let current = list
        .iter()
        .position(|entry| entry.tab == own)
        .and_then(|index| i64::try_from(index).ok())
        .unwrap_or(-1);
    let pinned = i64::try_from(pinned_count(list)).ok()?;

    in_range(
        Some(pinned.saturating_add(number).saturating_sub(1)),
        list.len(),
        current,
    )
}

/// What one input does to the help panel. `Pass` leaves it to the rest of the sidebar's keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpStep {
    Toggle,
    Close,
    Scroll(i64),
    Pass,
}

/// Whether a click at `col`,`row` lands on the hint in the bottom border of a pane `height` rows tall.
#[must_use]
pub fn hits_help_hint(col: usize, row: usize, height: usize) -> bool {
    let end = HINT_START_COL
        .saturating_add(HELP_HINT.chars().count())
        .saturating_add(HINT_PAD);

    row.saturating_add(1) == height && col >= HINT_START_COL && col < end
}

/// `?` or a click on the hint toggles; while open, Esc closes and j/k/up/down scroll; anything else passes.
#[must_use]
pub fn help_key_step(open: bool, input: &Input, height: usize) -> HelpStep {
    let key = match input {
        Input::Click { col, row } => {
            return if hits_help_hint(*col, *row, height) {
                HelpStep::Toggle
            } else {
                HelpStep::Pass
            };
        }
        Input::Key { key } => key.as_str(),
    };

    match (key, open) {
        (HELP_KEY, _) => HelpStep::Toggle,
        ("escape", true) => HelpStep::Close,
        ("j" | "down", true) => HelpStep::Scroll(1),
        ("k" | "up", true) => HelpStep::Scroll(-1),
        _ => HelpStep::Pass,
    }
}
