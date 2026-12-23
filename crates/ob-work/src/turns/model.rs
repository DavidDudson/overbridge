//! The turns panel's model, pure (`src/turns.ts`): one entry per turn of the ring joined with what the workspace's history says happened
//! in it, a tree of rows, the selection and its movement.

use std::collections::BTreeSet;

use super::category::{Category, Counted, Facts, classify};

/// How long after a turn's stop its usage record may land.
const USAGE_LAG_MS: u64 = 10_000;

/// Files an expanded turn lists before it says how many more there are.
pub const FILES_SHOWN: usize = 12;

/// A file a turn changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnFile {
    pub repo: String,
    pub path: String,
    pub added: u64,
    pub deleted: u64,
}

/// A turn of the ring, as the panel reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingTurn {
    pub at: u64,
    pub ended_at: Option<u64>,
    /// The ring holds the turn's end trees: it stopped.
    pub ended: bool,
    pub prompt: Option<String>,
    pub files: Vec<TurnFile>,
}

/// What a history record says, of the kinds the panel reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordKind {
    /// A tool call that is about to run, with the label of a Bash program or skill.
    Tool {
        tool: String,
        label: Option<String>,
    },
    /// A check run.
    Check {
        failed: bool,
    },
    /// A usage record: the context tokens (input plus both caches) and the output tokens.
    Usage {
        context: u64,
        output: u64,
    },
    /// A context record's net growth over the turn before; negative after a compaction.
    Context {
        added: i64,
    },
    Other,
}

/// One history record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub at: u64,
    pub kind: RecordKind,
}

/// One turn with what happened in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnEntry {
    pub at: u64,
    pub ended_at: Option<u64>,
    pub running: bool,
    pub prompt: String,
    pub duration_ms: u64,
    pub calls: u64,
    /// Tool name and count, most used first.
    pub tools: Vec<(String, u64)>,
    pub checks: u64,
    pub failed_checks: u64,
    pub category: Category,
    pub labels: Vec<String>,
    /// Context plus output tokens, and output alone; unset with no usage record.
    pub tokens: Option<u64>,
    pub output: Option<u64>,
    /// Context tokens the turn added; unset with no context record.
    pub context_added: Option<i64>,
    pub files: Vec<TurnFile>,
    pub added: u64,
    pub deleted: u64,
    /// The repo that holds more than half of the change.
    pub repo: Option<String>,
    pub repos: Vec<String>,
}

impl TurnEntry {
    /// What the category totals read of the turn.
    #[must_use]
    pub const fn counted(&self) -> Counted {
        Counted {
            category: self.category,
            duration_ms: self.duration_ms,
            tokens: self.tokens,
            output: self.output,
        }
    }
}

/// The repo holding more than half of the turn's changed lines (files when no line counts).
#[must_use]
pub fn dominant_repo(files: &[TurnFile]) -> Option<String> {
    let mut weights: Vec<(&str, u64)> = Vec::new();

    for file in files {
        let weight = file.added.saturating_add(file.deleted).saturating_add(1);

        match weights.iter_mut().find(|(repo, _)| *repo == file.repo) {
            Some((_, sum)) => *sum = sum.saturating_add(weight),
            None => weights.push((&file.repo, weight)),
        }
    }

    let total: u64 = weights.iter().map(|(_, weight)| weight).sum();
    let mut sorted = weights;

    sorted.sort_by_key(|entry| std::cmp::Reverse(entry.1));

    sorted
        .first()
        .filter(|(_, weight)| weight.saturating_mul(2) > total)
        .map(|(repo, _)| (*repo).to_owned())
}

/// A stop record's turn, by ring index: the turn whose stop it follows (within `USAGE_LAG_MS`), else the turn running when it was written.
fn turn_of(ring: &[RingTurn], at: u64) -> Option<usize> {
    let stopped = ring.iter().rposition(|turn| {
        turn.ended_at
            .is_some_and(|ended| ended <= at && at <= ended.saturating_add(USAGE_LAG_MS))
    });

    stopped.or_else(|| ring.iter().rposition(|turn| turn.at <= at))
}

/// Each turn's context growth, by ring index, summed over its context records.
fn context_by_turn(ring: &[RingTurn], records: &[Record]) -> Vec<Option<i64>> {
    let mut out: Vec<Option<i64>> = vec![None; ring.len()];

    for record in records {
        let RecordKind::Context { added } = record.kind else {
            continue;
        };

        if let Some(sum) = turn_of(ring, record.at).and_then(|index| out.get_mut(index)) {
            *sum = Some(sum.unwrap_or(0).saturating_add(added));
        }
    }

    out
}

/// Each usage record's turn, by ring index.
fn usage_by_turn(ring: &[RingTurn], records: &[Record]) -> Vec<Vec<(u64, u64)>> {
    let mut out: Vec<Vec<(u64, u64)>> = ring.iter().map(|_| Vec::new()).collect();

    for record in records {
        let RecordKind::Usage { context, output } = record.kind else {
            continue;
        };

        if let Some(list) = turn_of(ring, record.at).and_then(|index| out.get_mut(index)) {
            list.push((context, output));
        }
    }

    out
}

/// Entries newest first. `now` ends a running turn's duration and window.
#[must_use]
pub fn entries_of(ring: &[RingTurn], records: &[Record], now: u64) -> Vec<TurnEntry> {
    let usage = usage_by_turn(ring, records);
    let context = context_by_turn(ring, records);
    let mut entries: Vec<TurnEntry> = ring
        .iter()
        .enumerate()
        .map(|(index, turn)| {
            let next = ring
                .get(index.saturating_add(1))
                .map_or(now, |following| following.at);
            let running = !turn.ended && index.saturating_add(1) == ring.len();

            let mut entry = entry_of(
                turn,
                next,
                running,
                records,
                usage.get(index).map_or(&[][..], Vec::as_slice),
            );

            entry.context_added = context.get(index).copied().flatten();

            entry
        })
        .collect();

    entries.reverse();

    entries
}

fn entry_of(
    turn: &RingTurn,
    next: u64,
    running: bool,
    records: &[Record],
    usage: &[(u64, u64)],
) -> TurnEntry {
    let end = turn.ended_at.unwrap_or(next);
    let mut tools: Vec<(String, u64)> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let (mut checks, mut failed_checks): (u64, u64) = (0, 0);

    for record in records
        .iter()
        .filter(|record| record.at >= turn.at && record.at <= end)
    {
        match &record.kind {
            RecordKind::Tool { tool, label } => {
                match tools.iter_mut().find(|(name, _)| name == tool) {
                    Some((_, calls)) => *calls = calls.saturating_add(1),
                    None => tools.push((tool.clone(), 1)),
                }

                if let Some(found) = label.as_ref().filter(|found| !found.is_empty())
                    && !labels.contains(found)
                {
                    labels.push(found.clone());
                }
            }
            RecordKind::Check { failed } => {
                checks = checks.saturating_add(1);
                failed_checks = failed_checks.saturating_add(u64::from(*failed));
            }
            RecordKind::Usage { .. } | RecordKind::Context { .. } | RecordKind::Other => {}
        }
    }

    tools.sort_by_key(|entry| std::cmp::Reverse(entry.1));

    let prompt = turn
        .prompt
        .clone()
        .unwrap_or_else(|| "(no prompt recorded)".to_owned());
    let category = classify(&Facts {
        prompt: &prompt,
        tools: &tools,
        labels: &labels,
        checks,
        files: turn.files.len(),
    });
    let totals = (!usage.is_empty()).then(|| {
        (
            usage
                .iter()
                .map(|(context, output)| context.saturating_add(*output))
                .sum::<u64>(),
            usage.iter().map(|(_, output)| output).sum::<u64>(),
        )
    });
    let mut repos: Vec<String> = Vec::new();

    for file in &turn.files {
        if !repos.contains(&file.repo) {
            repos.push(file.repo.clone());
        }
    }

    TurnEntry {
        at: turn.at,
        ended_at: turn.ended_at,
        running,
        prompt,
        duration_ms: end.saturating_sub(turn.at),
        calls: tools.iter().map(|(_, calls)| calls).sum(),
        tools,
        checks,
        failed_checks,
        category,
        labels,
        tokens: totals.map(|(tokens, _)| tokens),
        output: totals.map(|(_, output)| output),
        context_added: None,
        added: turn.files.iter().map(|file| file.added).sum(),
        deleted: turn.files.iter().map(|file| file.deleted).sum(),
        repo: dominant_repo(&turn.files),
        repos,
        files: turn.files.clone(),
    }
}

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
