use ob_propose::{Batch, ChangeProposal, Status, result_of};

use crate::input::Input;
use crate::text::{CYAN, ESC, GREEN, RED, RESET, bold, clip_ansi, colorize, dim, is_unsafe, safe};
use crate::word::{paint_segs, word_segments};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Review,
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UiState {
    pub current: Option<u64>,
    pub top: usize,
    pub mode: Mode,
    pub input: String,
    /// Cleared by the next key.
    pub notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    Approve,
    Deny,
    Edit,
    Change(String),
    Rewrite(String),
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub state: UiState,
    pub action: Action,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Room {
    pub body: usize,
    pub height: usize,
}

const FOOTER: &str = "y approve  n deny  c change  e edit  j/k scroll  q close";

impl UiState {
    #[must_use]
    pub(crate) const fn initial() -> Self {
        Self {
            current: None,
            top: 0,
            mode: Mode::Review,
            input: String::new(),
            notice: None,
        }
    }
}

#[must_use]
pub(crate) fn current_of<'batch>(
    state: &UiState,
    batch: &'batch Batch,
) -> Option<&'batch ChangeProposal> {
    batch
        .proposals
        .iter()
        .find(|proposal| Some(proposal.id) == state.current && proposal.status == Status::Pending)
}

/// Moves to the next pending proposal when the current one is gone (decided or revised away), resetting the scroll.
#[must_use]
pub(crate) fn settle(state: UiState, batch: &Batch) -> UiState {
    if current_of(&state, batch).is_some() {
        return state;
    }

    let next = batch
        .next_pending(state.current.unwrap_or(0))
        .map(|proposal| proposal.id);

    UiState {
        current: next,
        top: 0,
        mode: Mode::Review,
        input: String::new(),
        notice: None,
    }
}

fn printable(key: &str) -> bool {
    let mut letters = key.chars();

    match (letters.next(), letters.next()) {
        (Some(letter), None) => letter >= ' ' && !('\u{7f}'..='\u{9f}').contains(&letter),
        _ => false,
    }
}

/// A note is one line, so a paste's line breaks and tabs become spaces.
fn one_line(pasted: &str) -> String {
    pasted
        .split(['\r', '\n'])
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\t', " ")
        .chars()
        .filter(|letter| !letter.is_control())
        .collect()
}

fn pasted_note(state: &UiState, pasted: &str) -> Step {
    Step {
        state: UiState {
            input: format!("{}{}", state.input, one_line(pasted)),
            ..state.clone()
        },
        action: Action::None,
    }
}

fn step_note(state: &UiState, key: &str) -> Step {
    let keep = |input: String| UiState {
        input,
        ..state.clone()
    };

    match key {
        "escape" | "ctrl-c" => Step {
            state: UiState {
                mode: Mode::Review,
                input: String::new(),
                ..state.clone()
            },
            action: Action::None,
        },
        "enter" => {
            let text = state.input.trim();

            if text.is_empty() {
                Step {
                    state: state.clone(),
                    action: Action::None,
                }
            } else {
                Step {
                    state: UiState {
                        mode: Mode::Review,
                        input: String::new(),
                        ..state.clone()
                    },
                    action: Action::Change(text.to_owned()),
                }
            }
        }
        "\u{7f}" | "\u{8}" => {
            let mut text: Vec<char> = state.input.chars().collect();

            text.pop();

            Step {
                state: keep(text.into_iter().collect()),
                action: Action::None,
            }
        }
        _ if printable(key) => Step {
            state: keep(format!("{}{key}", state.input)),
            action: Action::None,
        },
        _ => Step {
            state: state.clone(),
            action: Action::None,
        },
    }
}

fn scrolled(state: &UiState, to: i64, room: Room) -> UiState {
    let limit = i64::try_from(room.body)
        .unwrap_or(i64::MAX)
        .saturating_sub(i64::try_from(room.height).unwrap_or(0));
    let top = usize::try_from(to.min(limit).max(0)).unwrap_or(0);

    UiState {
        top,
        ..state.clone()
    }
}

fn scroll_target(key: &str, top: i64, room: Room) -> Option<i64> {
    let height = i64::try_from(room.height).unwrap_or(0);
    let down = |amount: i64| top.saturating_add(amount);
    let up = |amount: i64| top.saturating_sub(amount);

    Some(match key {
        "j" | "down" => down(1),
        "k" | "up" => up(1),
        "pgdn" => down(height.saturating_sub(1)),
        "pgup" => up(height.saturating_sub(1)),
        "halfdown" => down(height.div_euclid(2)),
        "halfup" => up(height.div_euclid(2)),
        "home" => 0,
        "end" => i64::try_from(room.body).unwrap_or(i64::MAX),
        _ => return None,
    })
}

#[must_use]
pub(crate) fn step(state: &UiState, input: &Input, room: Room) -> Step {
    let none = |state: &UiState| Step {
        state: state.clone(),
        action: Action::None,
    };
    let top = i64::try_from(state.top).unwrap_or(0);

    match input {
        Input::Wheel(lines) => Step {
            state: scrolled(state, top.saturating_add(i64::from(*lines)), room),
            action: Action::None,
        },
        Input::Paste(pasted) if state.mode == Mode::Note => pasted_note(state, pasted),
        Input::Paste(_) | Input::Other => none(state),
        Input::Key(key) if state.mode == Mode::Note => step_note(state, key),
        Input::Key(key) => match key.as_str() {
            "c" => Step {
                state: UiState {
                    mode: Mode::Note,
                    input: String::new(),
                    ..state.clone()
                },
                action: Action::None,
            },
            "y" => Step {
                state: state.clone(),
                action: Action::Approve,
            },
            "n" => Step {
                state: state.clone(),
                action: Action::Deny,
            },
            "e" => Step {
                state: state.clone(),
                action: Action::Edit,
            },
            "q" | "ctrl-c" | "escape" => Step {
                state: state.clone(),
                action: Action::Quit,
            },
            other => scroll_target(other, top, room).map_or_else(
                || none(state),
                |to| Step {
                    state: scrolled(state, to, room),
                    action: Action::None,
                },
            ),
        },
    }
}

/// A `--- ` line is a file header only when a `+++ ` line follows; a removed line may itself start with `--`.
fn is_removed(lines: &[String], index: usize) -> bool {
    lines.get(index).is_some_and(|line| {
        line.starts_with('-')
            && !(line.starts_with("--- ")
                && lines
                    .get(index.saturating_add(1))
                    .is_some_and(|next| next.starts_with("+++ ")))
    })
}

fn is_added(lines: &[String], index: usize) -> bool {
    lines.get(index).is_some_and(|line| {
        line.starts_with('+')
            && !(line.starts_with("+++ ")
                && index
                    .checked_sub(1)
                    .and_then(|prior| lines.get(prior))
                    .is_some_and(|before| before.starts_with("--- ")))
    })
}

fn color_diff_line(line: &str) -> String {
    let header = [
        "diff --git",
        "index ",
        "--- ",
        "+++ ",
        "new file",
        "deleted file",
    ];

    if line.starts_with("@@") {
        colorize(line, CYAN)
    } else if header.iter().any(|lead| line.starts_with(lead)) {
        dim(line)
    } else if line.starts_with('+') {
        colorize(line, GREEN)
    } else if line.starts_with('-') {
        colorize(line, RED)
    } else {
        line.to_owned()
    }
}

/// Swaps in word-marked lines only when the pair reads as an edit.
fn mark_pair(out: &mut [String], lines: &[String], old_at: usize, new_at: usize) {
    let old_line = lines.get(old_at).and_then(|line| line.get(1..));
    let new_line = lines.get(new_at).and_then(|line| line.get(1..));
    let Some(pair) = old_line
        .zip(new_line)
        .and_then(|(old, new)| word_segments(old, new))
    else {
        return;
    };

    for (at, sign, code, segs) in [
        (old_at, '-', RED, &pair.old),
        (new_at, '+', GREEN, &pair.new),
    ] {
        if let Some(slot) = out.get_mut(at) {
            *slot = format!(
                "{ESC}[{code}m{sign}{RESET}{}",
                paint_segs(segs, &format!("{ESC}[{code}m"))
            );
        }
    }
}

/// A removed line and its replacement bold only their changed words.
#[must_use]
pub(crate) fn color_diff_lines(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = lines.iter().map(|line| color_diff_line(line)).collect();
    let mut index = 0_usize;

    while index < lines.len() {
        if !is_removed(lines, index) {
            index = index.saturating_add(1);

            continue;
        }

        let mut end = index;

        while end < lines.len() && is_removed(lines, end) {
            end = end.saturating_add(1);
        }

        let mut stop = end;

        while stop < lines.len() && is_added(lines, stop) {
            stop = stop.saturating_add(1);
        }

        for offset in 0..end.saturating_sub(index).min(stop.saturating_sub(end)) {
            mark_pair(
                &mut out,
                lines,
                index.saturating_add(offset),
                end.saturating_add(offset),
            );
        }

        index = stop.max(index.saturating_add(1));
    }

    out
}

fn visible(line: &str) -> String {
    line.replace('\t', "    ")
        .chars()
        .map(|letter| if is_unsafe(letter) { '·' } else { letter })
        .collect()
}

fn soft_wrap(line: &str, cols: usize) -> Vec<String> {
    let marker = if line.starts_with('+') { "+" } else { " " };
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut used = 0_usize;

    for letter in line.chars() {
        let columns = if letter.is_ascii() { 1 } else { 2 };

        if used.saturating_add(columns) > cols && used > 1 {
            rows.push(std::mem::replace(&mut row, marker.to_owned()));
            used = 1;
        }
        row.push(letter);
        used = used.saturating_add(columns);
    }
    rows.push(row);

    rows
}

fn diff_lines(proposal: &ChangeProposal, cols: usize) -> Vec<String> {
    let trimmed = proposal
        .diff
        .strip_suffix('\n')
        .map_or(proposal.diff.as_str(), |rest| {
            rest.strip_suffix('\r').unwrap_or(rest)
        });
    let mut lines: Vec<String> = trimmed.split('\n').map(safe).collect();

    if proposal.reply.is_some() {
        lines = lines
            .iter()
            .flat_map(|line| soft_wrap(&visible(line), cols))
            .collect();
    }

    color_diff_lines(&lines)
}

fn head_rows(batch: &Batch, proposal: &ChangeProposal) -> Vec<String> {
    let place = batch
        .proposals
        .iter()
        .position(|other| other.id == proposal.id)
        .map_or(0, |at| at.saturating_add(1));
    let decided = batch
        .proposals
        .iter()
        .filter(|other| !matches!(other.status, Status::Pending | Status::Changed))
        .count();
    let revision = if proposal.rev > 0 {
        format!(" · revision {}", proposal.rev)
    } else {
        String::new()
    };
    let applied = if proposal.applied {
        " · already in the tree"
    } else {
        ""
    };
    let mut rows = vec![
        format!(
            "{}{}",
            bold(&format!("Proposal {place} of {}", batch.proposals.len())),
            dim(&format!(
                " · {decided} decided · {} · {} in {}{revision}{applied}",
                proposal.kind.word(),
                safe(&proposal.file),
                safe(&proposal.dir)
            ))
        ),
        dim(&format!("Reason: {}", safe(&proposal.why))),
    ];

    if let Some(error) = &proposal.error {
        rows.push(colorize(&format!("Could not apply: {}", safe(error)), RED));
    }

    rows
}

fn rest_lines(batch: &Batch) -> Vec<String> {
    if batch.is_done() {
        let mut rows = vec![
            bold("All proposals decided"),
            String::new(),
            result_of(batch).summary,
            String::new(),
        ];

        for proposal in &batch.proposals {
            let note = proposal
                .note
                .as_ref()
                .map_or_else(String::new, |text| format!(" — {}", safe(text)));

            rows.push(format!(
                "  {}. {:<8} {:<8} {}{note}",
                proposal.id,
                proposal.status.word(),
                proposal.kind.word(),
                safe(&proposal.file)
            ));
        }

        rows.push(String::new());
        rows.push(dim("The agent has the result. Press any key to close"));

        return rows;
    }

    let unseen: Vec<u64> = batch
        .unreported()
        .iter()
        .map(|proposal| proposal.id)
        .collect();
    let mut rows = vec![bold("Waiting for the agent to revise"), String::new()];

    for proposal in batch
        .proposals
        .iter()
        .filter(|proposal| proposal.status == Status::Changed)
    {
        let sent = if unseen.contains(&proposal.id) {
            String::new()
        } else {
            dim("  (sent)")
        };

        rows.push(format!(
            "  {}. {} — {}{sent}",
            proposal.id,
            safe(&proposal.file),
            safe(proposal.note.as_deref().unwrap_or(""))
        ));
    }

    rows
}

#[must_use]
pub(crate) fn body_of(
    batch: &Batch,
    proposal: Option<&ChangeProposal>,
    cols: usize,
) -> Vec<String> {
    proposal.map_or_else(|| rest_lines(batch), |shown| diff_lines(shown, cols))
}

#[must_use]
pub(crate) fn body_height(rows: usize, proposal: Option<&ChangeProposal>, batch: &Batch) -> usize {
    rows.saturating_sub(
        proposal
            .map_or(1, |shown| head_rows(batch, shown).len())
            .saturating_add(1),
    )
    .max(1)
}

#[must_use]
pub(crate) fn screen(state: &UiState, batch: &Batch, rows: usize, cols: usize) -> Vec<String> {
    let shown = current_of(state, batch);
    let head = shown.map_or_else(
        || vec![bold("Proposals")],
        |proposal| head_rows(batch, proposal),
    );
    let height = rows.saturating_sub(head.len().saturating_add(1)).max(1);
    let body = body_of(batch, shown, cols);
    let foot = if state.mode == Mode::Note {
        format!("change> {}█   ⏎ send to agent   esc cancel", state.input)
    } else if let Some(why) = &state.notice {
        colorize(&format!("Not done: {}", safe(why)), RED)
    } else if shown.is_some() {
        FOOTER.to_owned()
    } else {
        String::new()
    };
    let mut out = head;

    out.extend((0..height).map(|line| {
        body.get(state.top.saturating_add(line))
            .cloned()
            .unwrap_or_default()
    }));
    out.push(dim(&foot));

    out.iter().map(|line| clip_ansi(line, cols)).collect()
}
