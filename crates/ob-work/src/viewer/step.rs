//! The diff viewer's layout and key handling, pure (`src/diff-viewer.ts`): the list column, the chosen file, scrolling, and the
//! summary view.

use ob_diff::FileStatus;

use super::input::Input;
use super::term::{BOLD, GREEN, RED, RESET, dim, fit, inverse, tail_fit, text_width};
use super::view::{DiffView, Numstat, header_line};

/// One file of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ViewerFile {
    /// What the list shows: the path, prefixed with the repo when the workspace has several.
    pub(super) label: String,
    pub(super) status: FileStatus,
    pub(super) added: usize,
    pub(super) removed: usize,
    /// Set when the focused mode hides the file: the kind of noise, or `noise` for several.
    pub(super) noise: Option<String>,
}

/// The list takes a quarter of the width, at least this many columns.
const LIST_MIN_COLUMNS: usize = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Widths {
    pub(super) list: usize,
    pub(super) right: usize,
}

/// How the viewer lays out: the file list beside a side-by-side diff (the overlay), or the diff alone, inline (the tab's column).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    Split,
    Inline,
}

/// Columns of the list and of the diff beside it; one column between them holds the divider.
pub(super) fn widths(columns: usize, layout: Layout) -> Widths {
    if layout == Layout::Inline {
        return Widths {
            list: 0,
            right: columns.max(1),
        };
    }
    let list = (columns / 4)
        .max(LIST_MIN_COLUMNS)
        .min(columns.saturating_sub(2).max(1));

    Widths {
        list,
        right: columns.saturating_sub(list).saturating_sub(1).max(1),
    }
}

const fn status_letter(status: FileStatus) -> char {
    match status {
        FileStatus::Modified => 'M',
        FileStatus::Added => 'A',
        FileStatus::Deleted => 'D',
        FileStatus::Renamed => 'R',
    }
}

/// One list row, in the width: the name (its end, when it does not fit) and the counts, the chosen file inverted.
pub(super) fn list_row(file: &ViewerFile, selected: bool, width: usize) -> String {
    let counts = format!("+{} \u{2212}{}", file.added, file.removed);
    let room = width
        .saturating_sub(text_width(&counts))
        .saturating_sub(2)
        .max(1);
    let name = tail_fit(
        &format!("{} {}", status_letter(file.status), file.label),
        room,
    );
    let whole = format!(" {name} {counts}");
    let plain = fit(&whole, width);

    if selected {
        return inverse(&plain);
    }

    if file.noise.is_some() {
        return dim(&plain);
    }

    // the counts do not fit: the colours would push the divider off its column
    if text_width(&whole) > width {
        return plain;
    }

    format!(
        " {name} {GREEN}+{}{RESET} {RED}\u{2212}{}{RESET}{}",
        file.added,
        file.removed,
        " ".repeat(width.saturating_sub(text_width(&plain)))
    )
}

/// The first list row to show so the chosen file stays in a window of the height, moving as little as it can.
pub(super) fn list_top_for(sel: usize, top: usize, height: usize, count: usize) -> usize {
    let max = count.saturating_sub(height);

    if sel < top {
        sel.min(max)
    } else if sel >= top.saturating_add(height) {
        sel.saturating_sub(height).saturating_add(1).min(max)
    } else {
        top.min(max)
    }
}

/// The file whose section holds the line; `starts` is each file's first line, ascending.
pub(super) fn file_at(starts: &[usize], line: usize) -> usize {
    starts.iter().rposition(|start| *start <= line).unwrap_or(0)
}

pub(super) fn clamp_top(top: usize, total: usize, height: usize) -> usize {
    top.min(total.saturating_sub(height))
}

/// The summary view: the totals under the header, one row per file with its counts and why the focused mode hides it, then the
/// focused counts.
pub(super) fn summary_lines(
    files: &[ViewerFile],
    view: &DiffView,
    stats: &[String],
    clock: &dyn Fn(i64) -> String,
) -> Vec<String> {
    let total = files.iter().fold(Numstat::default(), |sum, file| {
        sum.plus(Numstat {
            files: 1,
            added: file.added,
            deleted: file.removed,
        })
    });
    let mut out = vec![header_line(view, total, None, clock), String::new()];
    let name_width = files
        .iter()
        .map(|file| text_width(&file.label))
        .max()
        .unwrap_or(0)
        .clamp(4, 60);

    for file in files {
        let color = match file.status {
            FileStatus::Added => GREEN,
            FileStatus::Deleted => RED,
            FileStatus::Modified | FileStatus::Renamed => "",
        };
        let why = file.noise.as_ref().map_or_else(String::new, |noise| {
            dim(&format!("  hidden when focused: {noise}"))
        });

        out.push(format!(
            " {color}{}{RESET}  {}  {GREEN}+{}{RESET} {RED}\u{2212}{}{RESET}{why}",
            status_letter(file.status),
            tail_fit(&file.label, name_width),
            file.added,
            file.removed
        ));
    }

    if !stats.is_empty() {
        out.push(String::new());
        out.push(format!("{BOLD}focused view{RESET}"));
        out.extend(stats.iter().map(|line| format!("  {line}")));
    }

    if files.is_empty() {
        out.push(dim(" no changes"));
    }

    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ViewerState {
    /// The chosen file in the list.
    pub(super) sel: usize,
    /// First line of the diff (or of the summary) in the window.
    pub(super) top: usize,
    /// First file row in the list window.
    pub(super) list_top: usize,
    pub(super) summary: bool,
}

/// What a key asks of the loop beyond moving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Quit,
    Mode,
    Scope,
    Context,
    Refresh,
    Older,
    Newer,
}

/// What the keys need to know about the document on screen.
#[derive(Debug, Clone, Copy)]
pub(super) struct Context<'a> {
    /// First line of each file in the diff.
    pub(super) starts: &'a [usize],
    pub(super) doc_lines: usize,
    pub(super) summary_lines: usize,
    /// Rows of the body: the list and the diff each show this many.
    pub(super) height: usize,
    /// Columns of the list, where a click chooses a file.
    pub(super) list_width: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stepped {
    pub(super) state: ViewerState,
    pub(super) action: Option<Action>,
}

/// Moves the diff to where the file starts and leaves the summary.
pub(super) fn jump(state: &ViewerState, ctx: &Context<'_>, sel: usize) -> ViewerState {
    let at = sel.min(ctx.starts.len().saturating_sub(1));

    ViewerState {
        sel: at,
        top: clamp_top(
            ctx.starts.get(at).copied().unwrap_or(0),
            ctx.doc_lines,
            ctx.height,
        ),
        list_top: list_top_for(at, state.list_top, ctx.height, ctx.starts.len()),
        summary: false,
    }
}

fn action_of(key: &str) -> Option<Action> {
    Some(match key {
        "q" | "escape" | "ctrl-c" => Action::Quit,
        "v" => Action::Mode,
        "t" => Action::Scope,
        "c" => Action::Context,
        "r" => Action::Refresh,
        "[" => Action::Older,
        "]" => Action::Newer,
        _ => return None,
    })
}

/// Scrolling moves the diff, and the list's choice follows to the file in view.
fn scrolled(state: &ViewerState, ctx: &Context<'_>, top: usize) -> Stepped {
    let total = if state.summary {
        ctx.summary_lines
    } else {
        ctx.doc_lines
    };
    let next = clamp_top(top, total, ctx.height);
    let sel = if state.summary {
        state.sel
    } else {
        file_at(ctx.starts, next)
    };

    Stepped {
        state: ViewerState {
            sel,
            top: next,
            list_top: list_top_for(sel, state.list_top, ctx.height, ctx.starts.len()),
            summary: state.summary,
        },
        action: None,
    }
}

/// Where a scrolling key puts the top line, from the current one; None for a key that does not scroll.
fn scroll_target(key: &str, top: usize, total: usize, height: usize) -> Option<usize> {
    let page = height.saturating_sub(1).max(1);
    let half = (height / 2).max(1);

    Some(match key {
        "j" => top.saturating_add(1),
        "k" => top.saturating_sub(1),
        "pgdn" | " " => top.saturating_add(page),
        "pgup" | "b" => top.saturating_sub(page),
        "halfdown" => top.saturating_add(half),
        "halfup" => top.saturating_sub(half),
        "g" | "home" => 0,
        "G" | "end" => total,
        _ => return None,
    })
}

fn step_key(state: &ViewerState, key: &str, ctx: &Context<'_>) -> Stepped {
    let same = |state: ViewerState| Stepped {
        state,
        action: None,
    };

    if let Some(action) = action_of(key) {
        return Stepped {
            state: *state,
            action: Some(action),
        };
    }

    if key == "s" {
        return same(if state.summary {
            jump(state, ctx, state.sel)
        } else {
            ViewerState {
                summary: true,
                top: 0,
                ..*state
            }
        });
    }

    match key {
        "up" | "p" => return same(jump(state, ctx, state.sel.saturating_sub(1))),
        "down" | "n" => return same(jump(state, ctx, state.sel.saturating_add(1))),
        "enter" => return same(jump(state, ctx, state.sel)),
        _ => {}
    }
    let total = if state.summary {
        ctx.summary_lines
    } else {
        ctx.doc_lines
    };

    scroll_target(key, state.top, total, ctx.height)
        .map_or_else(|| same(*state), |top| scrolled(state, ctx, top))
}

/// The state after one input, and the action it asks for.
pub(super) fn step(state: &ViewerState, input: &Input, ctx: &Context<'_>) -> Stepped {
    let same = Stepped {
        state: *state,
        action: None,
    };

    match input {
        Input::Wheel(lines) => {
            let by = usize::try_from(lines.unsigned_abs()).unwrap_or(0);

            scrolled(
                state,
                ctx,
                if *lines < 0 {
                    state.top.saturating_sub(by)
                } else {
                    state.top.saturating_add(by)
                },
            )
        }
        Input::Drag { .. } | Input::Release { .. } => same,
        Input::Click { col, row } => {
            let index = state.list_top.saturating_add(*row).saturating_sub(1);

            if *col < ctx.list_width && (1..=ctx.height).contains(row) && index < ctx.starts.len() {
                return Stepped {
                    state: jump(state, ctx, index),
                    action: None,
                };
            }

            same
        }
        Input::Key(key) => step_key(state, key, ctx),
    }
}

/// Where the viewer runs: the tab's own diff column never closes (q reads git again), the overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Column {
    Tab,
    Overlay,
}

/// The keys the footer lists.
pub(super) fn footer(view: &DiffView, summary: bool, column: Column) -> String {
    format!(
        " ↑↓ file  j/k wheel scroll  v {}  s {}  c {}  t {}  [ ] recent  r refresh  q {}",
        if view.full { "focused" } else { "full" },
        if summary { "diff" } else { "summary" },
        if view.relaxed { "tight" } else { "relaxed" },
        if view.turn { "branch" } else { "turn" },
        if column == Column::Tab {
            "refresh"
        } else {
            "close"
        }
    )
}
