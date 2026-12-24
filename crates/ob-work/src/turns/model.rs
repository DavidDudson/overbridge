//! The turns panel's model, pure (`src/turns.ts`): the entries of `ob_turn::timeline` as a tree of rows, the selection and its movement.

use std::collections::BTreeSet;

pub use ob_turn::timeline::{
    Record, RecordKind, RingTurn, TurnEntry, TurnFile, dominant_repo, entries_of,
};

/// Files an expanded turn lists before it says how many more there are.
pub const FILES_SHOWN: usize = 12;

/// A row on screen.
#[derive(Debug, Clone)]
pub enum Row<'entries> {
    Turn {
        turn: &'entries TurnEntry,
        expanded: bool,
    },
    Detail {
        turn: &'entries TurnEntry,
        text: String,
    },
    File {
        turn: &'entries TurnEntry,
        file: &'entries TurnFile,
    },
}

impl<'entries> Row<'entries> {
    /// The turn the row belongs to.
    #[must_use]
    pub const fn turn(&self) -> &'entries TurnEntry {
        match self {
            Self::Turn { turn, .. } | Self::Detail { turn, .. } | Self::File { turn, .. } => turn,
        }
    }
}

/// `1.2M`, `34k`, `870`.
#[must_use]
pub fn compact(count: u64) -> String {
    if count >= 1_000_000 {
        let value = float(count) / 1_000_000.0;
        let tie = count.checked_rem(250_000) == Some(0)
            && count
                .checked_div(250_000)
                .is_some_and(|quarters| quarters.checked_rem(2) == Some(1));

        // `toFixed` rounds an exact tie up where Rust rounds it to even
        let shown = if tie { value + 0.05 } else { value };

        return format!("{shown:.1}M");
    }

    if count >= 1_000 {
        return format!("{}k", (float(count) / 1_000.0).round());
    }

    count.to_string()
}

/// A count as the double JavaScript would divide, exact up to 2^53.
fn float(count: u64) -> f64 {
    let high = u32::try_from(count >> 32).unwrap_or(u32::MAX);
    let low = u32::try_from(count & u64::from(u32::MAX)).unwrap_or(u32::MAX);

    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

/// `part` of `whole` as a rounded percentage; empty when there is no whole.
#[must_use]
pub fn percent(part: u64, whole: u64) -> String {
    if whole == 0 {
        return String::new();
    }

    format!("{}%", (float(part) / float(whole) * 100.0).round())
}

/// `5s`, `2m05s`, `1h00m`.
#[must_use]
pub fn duration(ms: u64) -> String {
    let seconds = ms.saturating_add(500).checked_div(1000).unwrap_or(0);

    if seconds < 60 {
        return format!("{seconds}s");
    }

    let minutes = seconds / 60;

    if minutes < 60 {
        format!("{minutes}m{:02}s", seconds % 60)
    } else {
        format!("{}h{:02}m", minutes / 60, minutes % 60)
    }
}

/// The rows on screen: each turn, and under an expanded one its details and files. `clock` is a time of day, `HH:MM:SS`.
#[must_use]
pub fn rows_of<'entries>(
    entries: &'entries [TurnEntry],
    expanded: &BTreeSet<u64>,
    clock: &dyn Fn(u64) -> String,
) -> Vec<Row<'entries>> {
    let mut rows = Vec::new();

    for turn in entries {
        let open = expanded.contains(&turn.at);

        rows.push(Row::Turn {
            turn,
            expanded: open,
        });

        if !open {
            continue;
        }

        let stopped = turn.ended_at.map_or_else(
            || " · running".to_owned(),
            |at| format!(" · stopped {}", clock(at)),
        );
        let tokens = turn.tokens.map_or_else(String::new, |count| {
            format!(
                " · {} tokens ({} out)",
                compact(count),
                compact(turn.output.unwrap_or(0))
            )
        });
        let tools = if turn.tools.is_empty() {
            "no tool calls".to_owned()
        } else {
            let list: Vec<String> = turn
                .tools
                .iter()
                .map(|(name, count)| format!("{name} {count}"))
                .collect();

            format!("tools: {}", list.join(" · "))
        };
        let mut details = vec![
            format!(
                "started {}{stopped} · {}",
                clock(turn.at),
                duration(turn.duration_ms)
            ),
            format!("category: {}{tokens}", turn.category.name()),
            tools,
        ];

        if turn.checks > 0 {
            let failed = if turn.failed_checks > 0 {
                format!(" ({} failed)", turn.failed_checks)
            } else {
                String::new()
            };

            details.push(format!("checks: {}{failed}", turn.checks));
        }

        if !turn.repos.is_empty() {
            let mostly = turn
                .repo
                .as_ref()
                .map_or_else(String::new, |repo| format!(" (mostly {repo})"));

            details.push(format!("repos: {}{mostly}", turn.repos.join(", ")));
        }

        rows.extend(details.into_iter().map(|text| Row::Detail { turn, text }));
        rows.extend(
            turn.files
                .iter()
                .take(FILES_SHOWN)
                .map(|file| Row::File { turn, file }),
        );

        if turn.files.len() > FILES_SHOWN {
            rows.push(Row::Detail {
                turn,
                text: format!(
                    "… {} more files",
                    turn.files.len().saturating_sub(FILES_SHOWN)
                ),
            });
        }
    }

    rows
}

/// The selected row's key: a turn's `at`, plus the file when a file row is selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sel {
    pub at: u64,
    pub file: Option<String>,
}

/// The selection and what is expanded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TurnsState {
    pub sel: Option<Sel>,
    pub expanded: BTreeSet<u64>,
}

/// The key of a row; a detail row has none.
#[must_use]
pub fn key_of_row(row: &Row<'_>) -> Option<Sel> {
    match row {
        Row::Turn { turn, .. } => Some(Sel {
            at: turn.at,
            file: None,
        }),
        Row::File { turn, file } => Some(Sel {
            at: turn.at,
            file: Some(format!("{}/{}", file.repo, file.path)),
        }),
        Row::Detail { .. } => None,
    }
}

/// The row index the selection names; the first row when it names none.
#[must_use]
pub fn selected_index(rows: &[Row<'_>], sel: Option<&Sel>) -> usize {
    let (at, file) = sel.map_or((None, None), |found| (Some(found.at), found.file.as_ref()));

    rows.iter()
        .position(|row| {
            let key = key_of_row(row);

            key.as_ref().map(|found| found.at) == at
                && key.as_ref().and_then(|found| found.file.as_ref()) == file
        })
        .unwrap_or(0)
}

/// A movement or expansion key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnsKey {
    Up,
    Down,
    Top,
    Bottom,
    Toggle,
    Expand,
    Collapse,
}

/// The state after a movement or expansion key.
#[must_use]
pub fn step_turns(state: &TurnsState, rows: &[Row<'_>], key: TurnsKey) -> TurnsState {
    let at = selected_index(rows, state.sel.as_ref());
    let Some(row) = rows.get(at) else {
        return state.clone();
    };
    let order: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, candidate)| !matches!(candidate, Row::Detail { .. }))
        .map(|(index, _)| index)
        .collect();
    let move_to = |index: usize| TurnsState {
        sel: rows.get(index).and_then(key_of_row),
        expanded: state.expanded.clone(),
    };

    match key {
        TurnsKey::Top => order
            .first()
            .map_or_else(|| state.clone(), |index| move_to(*index)),
        TurnsKey::Bottom => order
            .last()
            .map_or_else(|| state.clone(), |index| move_to(*index)),
        TurnsKey::Up | TurnsKey::Down => {
            let next = if key == TurnsKey::Down {
                order.iter().find(|index| **index > at)
            } else {
                order.iter().rev().find(|index| **index < at)
            };

            next.map_or_else(|| state.clone(), |index| move_to(*index))
        }
        TurnsKey::Toggle | TurnsKey::Expand | TurnsKey::Collapse => {
            let mut expanded = state.expanded.clone();
            let turn_at = row.turn().at;

            match key {
                TurnsKey::Toggle if expanded.contains(&turn_at) => expanded.remove(&turn_at),
                TurnsKey::Toggle | TurnsKey::Expand => expanded.insert(turn_at),
                TurnsKey::Collapse
                | TurnsKey::Up
                | TurnsKey::Down
                | TurnsKey::Top
                | TurnsKey::Bottom => expanded.remove(&turn_at),
            };

            // a collapse from a file row lands on its turn, the file row being gone
            let sel = if expanded.contains(&turn_at) {
                state.sel.clone()
            } else {
                Some(Sel {
                    at: turn_at,
                    file: None,
                })
            };

            TurnsState { sel, expanded }
        }
    }
}

/// What the diff column should show for the selection: the turn's `at` (unset for the newest turn, which follows the live one) and the file to jump to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffTarget {
    pub at: Option<u64>,
    pub file: Option<TurnFile>,
}

/// The diff target of the selected row; none with no rows.
#[must_use]
pub fn target_of(rows: &[Row<'_>], sel: Option<&Sel>, entries: &[TurnEntry]) -> Option<DiffTarget> {
    let row = rows.get(selected_index(rows, sel))?;
    let newest = entries
        .first()
        .is_some_and(|first| first.at == row.turn().at);

    Some(DiffTarget {
        at: (!newest).then(|| row.turn().at),
        file: match row {
            Row::File { file, .. } => Some((*file).clone()),
            Row::Turn { .. } | Row::Detail { .. } => None,
        },
    })
}

/// The first row index to draw so the selection is in view of a `body`-row window starting at `top`.
#[must_use]
pub fn top_for(sel: usize, top: usize, body: usize, count: usize) -> usize {
    let wanted = if sel < top {
        sel
    } else if sel >= top.saturating_add(body) {
        sel.saturating_add(1).saturating_sub(body)
    } else {
        top
    };

    wanted.min(count.saturating_sub(body))
}
