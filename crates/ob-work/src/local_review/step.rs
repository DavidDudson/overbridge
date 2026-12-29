//! The chunk review of the local review pane, pure: the keys and the screen.
use std::collections::BTreeMap;

use ob_diffview::{Chunk, ChunkKind, ChunkNote, risk_of};
use ob_proto::gui::Risk;
use ob_termtext::{Color, bold, colorize, dim, one_line, plural};

use crate::tty::input::Input;
use crate::tty::style::clip_ansi;

const CHUNK_FOOTER: &str =
    "]/[ chunk  }/{ risky  j/k scroll  c note  s send notes  y approve and ship  r refresh  q back";
const EMPTY_REVIEW: &str = "no committed changes against the branch base";

/// One thing under review: a chunk of the branch diff, or the failure to read a repo's diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Item {
    pub(super) chunk: Chunk,
    pub(super) error: bool,
}

impl Item {
    pub(super) const fn hunk(chunk: Chunk) -> Self {
        Self {
            chunk,
            error: false,
        }
    }

    /// A chunk that says why `repo`'s diff is missing.
    pub(super) fn failed(repo: &str, why: &str) -> Self {
        Self {
            chunk: Chunk {
                repo: repo.to_owned(),
                file: String::new(),
                kind: ChunkKind::File,
                header: why.to_owned(),
                lines: Vec::new(),
                new_start: 0,
                new_end: 0,
            },
            error: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Review,
    Note,
}

/// Where the reviewer is in one workspace's chunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ui {
    pub(super) at: usize,
    pub(super) top: usize,
    pub(super) mode: Mode,
    pub(super) input: String,
    pub(super) notes: BTreeMap<String, String>,
}

impl Ui {
    pub(super) const fn new(notes: BTreeMap<String, String>) -> Self {
        Self {
            at: 0,
            top: 0,
            mode: Mode::Review,
            input: String::new(),
            notes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    None,
    Approve,
    Send,
    Back,
    Reload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Step {
    pub(super) ui: Ui,
    pub(super) act: Act,
    pub(super) notice: Option<String>,
}

pub(super) struct Ctx<'a> {
    pub(super) items: &'a [Item],
    pub(super) risks: &'a [Risk],
    pub(super) height: usize,
}

/// Control characters but tab become dots: text from the agent must not move the cursor or recolour the screen.
pub(super) fn safe(text: &str) -> String {
    text.chars()
        .map(|letter| {
            let code = u32::from(letter);

            if (code < 32 && letter != '\t') || (127..160).contains(&code) {
                '·'
            } else {
                letter
            }
        })
        .collect()
}

fn note_of<'a>(ui: &'a Ui, item: Option<&Item>) -> Option<&'a String> {
    item.and_then(|found| ui.notes.get(&found.chunk.key()))
        .filter(|note| !note.is_empty())
}

/// The notes of the chunks that have one, in chunk order.
pub(super) fn notes_in(ui: &Ui, items: &[Item]) -> Vec<ChunkNote> {
    items
        .iter()
        .filter_map(|item| {
            note_of(ui, Some(item)).map(|note| ChunkNote {
                chunk: item.chunk.clone(),
                note: note.clone(),
            })
        })
        .collect()
}

fn last_top(item: Option<&Item>, height: usize) -> usize {
    item.map_or(0, |found| found.chunk.lines.len().saturating_sub(height))
}

fn go_to(ui: &Ui, ctx: &Ctx<'_>, at: i64, end: bool) -> Ui {
    let last = i64::try_from(ctx.items.len().saturating_sub(1)).unwrap_or(0);
    let to = usize::try_from(at.clamp(0, last)).unwrap_or(0);

    Ui {
        at: to,
        top: if end {
            last_top(ctx.items.get(to), ctx.height)
        } else {
            0
        },
        ..ui.clone()
    }
}

fn index(at: usize) -> i64 {
    i64::try_from(at).unwrap_or(i64::MAX)
}

fn scroll(ui: &Ui, ctx: &Ctx<'_>, lines: i64) -> Ui {
    let max = index(last_top(ctx.items.get(ui.at), ctx.height));
    let top = index(ui.top).saturating_add(lines);
    let more = ui.at.saturating_add(1) < ctx.items.len();

    if top > max {
        return if index(ui.top) >= max && more {
            go_to(ui, ctx, index(ui.at).saturating_add(1), false)
        } else {
            Ui {
                top: usize::try_from(max).unwrap_or(0),
                ..ui.clone()
            }
        };
    }

    if top < 0 {
        return if ui.top == 0 && ui.at > 0 {
            go_to(ui, ctx, index(ui.at).saturating_sub(1), true)
        } else {
            Ui {
                top: 0,
                ..ui.clone()
            }
        };
    }

    Ui {
        top: usize::try_from(top).unwrap_or(0),
        ..ui.clone()
    }
}

fn risky(ctx: &Ctx<'_>) -> Vec<usize> {
    ctx.items
        .iter()
        .enumerate()
        .filter(|(_, item)| risk_of(&item.chunk, ctx.risks).is_some())
        .map(|(at, _)| at)
        .collect()
}

fn plain(ui: &Ui) -> Step {
    Step {
        ui: ui.clone(),
        act: Act::None,
        notice: None,
    }
}

fn noticed(ui: &Ui, text: &str) -> Step {
    Step {
        notice: Some(text.to_owned()),
        ..plain(ui)
    }
}

const fn moved(ui: Ui) -> Step {
    Step {
        ui,
        act: Act::None,
        notice: None,
    }
}

fn jump_risky(ui: &Ui, ctx: &Ctx<'_>, forward: bool) -> Step {
    let marked = risky(ctx);

    if marked.is_empty() {
        return noticed(ui, "the agent marked no chunk as risky");
    }

    let next = if forward {
        marked
            .iter()
            .copied()
            .find(|at| *at > ui.at)
            .or_else(|| marked.first().copied())
    } else {
        marked
            .iter()
            .copied()
            .rfind(|at| *at < ui.at)
            .or_else(|| marked.last().copied())
    };

    moved(go_to(ui, ctx, index(next.unwrap_or(0)), false))
}

fn with_note(ui: &Ui, item: Option<&Item>, text: &str) -> Ui {
    let mut notes = ui.notes.clone();

    if let Some(found) = item {
        if text.is_empty() {
            notes.remove(&found.chunk.key());
        } else {
            notes.insert(found.chunk.key(), text.to_owned());
        }
    }

    Ui {
        mode: Mode::Review,
        input: String::new(),
        notes,
        ..ui.clone()
    }
}

fn printable(key: &str) -> bool {
    let mut letters = key.chars();
    let (Some(letter), None) = (letters.next(), letters.next()) else {
        return false;
    };
    let code = u32::from(letter);

    code >= 32 && !(127..=159).contains(&code)
}

fn step_note(ui: &Ui, key: &str, item: Option<&Item>) -> Step {
    match key {
        "escape" | "ctrl-c" => moved(Ui {
            mode: Mode::Review,
            input: String::new(),
            ..ui.clone()
        }),
        "enter" => moved(with_note(ui, item, ui.input.trim())),
        "\u{7f}" | "\u{8}" => {
            let mut input = ui.input.clone();

            input.pop();

            moved(Ui {
                input,
                ..ui.clone()
            })
        }
        _ if printable(key) => moved(Ui {
            input: format!("{}{key}", ui.input),
            ..ui.clone()
        }),
        _ => plain(ui),
    }
}

fn note_target(ui: &Ui, ctx: &Ctx<'_>) -> Step {
    match ctx.items.get(ui.at) {
        Some(item) if !item.error => moved(Ui {
            mode: Mode::Note,
            input: note_of(ui, Some(item)).cloned().unwrap_or_default(),
            ..ui.clone()
        }),
        Some(_) => noticed(
            ui,
            "a note needs a chunk of the diff, not a failed load: r refreshes",
        ),
        None => noticed(ui, ""),
    }
}

fn approve_step(ui: &Ui, ctx: &Ctx<'_>) -> Step {
    let unsent = notes_in(ui, ctx.items).len();

    if ctx.items.iter().any(|item| item.error) {
        return noticed(
            ui,
            "part of the diff did not load, so it cannot be approved: r refreshes",
        );
    }

    if unsent > 0 {
        return noticed(
            ui,
            &format!(
                "{}: s sends them, or clear each with c and an empty line",
                plural(unsent, "unsent note")
            ),
        );
    }

    Step {
        act: Act::Approve,
        ..plain(ui)
    }
}

fn acting(ui: &Ui, act: Act) -> Step {
    Step { act, ..plain(ui) }
}

fn review_key(ui: &Ui, key: &str, ctx: &Ctx<'_>) -> Step {
    let page = index(ctx.height.saturating_sub(1).max(1));
    let at = index(ui.at);
    let last = index(ctx.items.len()).saturating_sub(1);

    match key {
        "]" => moved(go_to(ui, ctx, at.saturating_add(1), false)),
        "[" => moved(go_to(ui, ctx, at.saturating_sub(1), false)),
        "}" => jump_risky(ui, ctx, true),
        "{" => jump_risky(ui, ctx, false),
        "j" | "down" => moved(scroll(ui, ctx, 1)),
        "k" | "up" => moved(scroll(ui, ctx, -1)),
        "pgdn" | " " => moved(scroll(ui, ctx, page)),
        "pgup" => moved(scroll(ui, ctx, page.saturating_neg())),
        "home" | "g" => moved(go_to(ui, ctx, 0, false)),
        "end" | "G" => moved(go_to(ui, ctx, last, false)),
        "c" => note_target(ui, ctx),
        "s" if notes_in(ui, ctx.items).is_empty() => {
            noticed(ui, "no notes to send. Press c to add one to this chunk")
        }
        "s" => acting(ui, Act::Send),
        "y" => approve_step(ui, ctx),
        "r" => acting(ui, Act::Reload),
        "q" | "escape" | "ctrl-c" => acting(ui, Act::Back),
        _ => plain(ui),
    }
}

/// What one input does to the review.
pub(super) fn step(ui: &Ui, input: &Input, ctx: &Ctx<'_>) -> Step {
    match input {
        Input::Wheel(lines) if ui.mode == Mode::Review => moved(scroll(ui, ctx, *lines)),
        Input::Key(key) if ui.mode == Mode::Note => step_note(ui, key, ctx.items.get(ui.at)),
        Input::Key(key) => review_key(ui, key, ctx),
        Input::Paste(pasted) if ui.mode == Mode::Note => moved(Ui {
            input: format!("{}{}", ui.input, one_line(pasted)),
            ..ui.clone()
        }),
        Input::Paste(_)
        | Input::Wheel(_)
        | Input::Click { .. }
        | Input::Drag { .. }
        | Input::Release { .. } => plain(ui),
    }
}

/// Who is under review, for the title row.
pub(super) struct Head<'a> {
    pub(super) ws: &'a str,
    pub(super) summary: &'a str,
}

fn head_rows(ui: &Ui, items: &[Item], risks: &[Risk], head: &Head<'_>) -> Vec<String> {
    let ctx = Ctx {
        items,
        risks,
        height: 0,
    };
    let counts = [
        format!(
            "chunk {} of {}",
            if items.is_empty() {
                0
            } else {
                ui.at.saturating_add(1)
            },
            items.len()
        ),
        format!("{} risky", risky(&ctx).len()),
        plural(notes_in(ui, items).len(), "note"),
    ]
    .join(" · ");
    let mut rows = vec![format!(
        "{}{}",
        bold(&format!("local review · {}", safe(head.ws))),
        dim(&format!(" · {counts} · {}", safe(head.summary)))
    )];
    let Some(item) = items.get(ui.at) else {
        return rows;
    };
    let chunk = &item.chunk;

    rows.push(if item.error {
        colorize(&safe(&chunk.header), Color::Red)
    } else {
        format!(
            "{} {}",
            bold(&safe(&format!("{}/{}", chunk.repo, chunk.file))),
            if chunk.kind == ChunkKind::Hunk {
                colorize(&safe(&chunk.header), Color::Cyan)
            } else {
                dim(&safe(&chunk.header))
            }
        )
    });

    if let Some(risk) = risk_of(chunk, risks) {
        rows.push(colorize(
            &format!("⚠ risk: {}", safe(&risk.why)),
            Color::Yellow,
        ));
    }

    if let Some(note) = note_of(ui, Some(item)) {
        rows.push(colorize(&format!("✎ note: {}", safe(note)), Color::Purple));
    }

    rows
}

/// Rows the body of the review gets in a screen of `rows` lines.
pub(super) fn body_height(
    ui: &Ui,
    items: &[Item],
    risks: &[Risk],
    head: &Head<'_>,
    rows: usize,
) -> usize {
    rows.saturating_sub(head_rows(ui, items, risks, head).len())
        .saturating_sub(1)
        .max(1)
}

fn color_diff_line(line: &str) -> String {
    const HEADERS: [&str; 6] = [
        "diff --git",
        "index ",
        "--- ",
        "+++ ",
        "new file",
        "deleted file",
    ];

    if line.starts_with("@@") {
        colorize(line, Color::Cyan)
    } else if HEADERS.iter().any(|prefix| line.starts_with(prefix)) {
        dim(line)
    } else if line.starts_with('+') {
        colorize(line, Color::Green)
    } else if line.starts_with('-') {
        colorize(line, Color::Red)
    } else {
        line.to_owned()
    }
}

/// How big the screen is and what the footer says instead of the keys.
pub(super) struct Frame<'a> {
    pub(super) size: (usize, usize),
    pub(super) notice: &'a str,
}

/// The whole screen of the review: `rows` lines of at most `cols` columns.
pub(super) fn screen(
    ui: &Ui,
    items: &[Item],
    risks: &[Risk],
    head: &Head<'_>,
    frame: &Frame<'_>,
) -> Vec<String> {
    let (cols, rows) = frame.size;
    let notice = frame.notice;
    let mut out = head_rows(ui, items, risks, head);
    let height = body_height(ui, items, risks, head, rows);
    let body: Vec<String> = items.get(ui.at).map_or_else(
        || vec![dim(EMPTY_REVIEW)],
        |item| {
            item.chunk
                .lines
                .iter()
                .map(|line| color_diff_line(&safe(line)))
                .collect()
        },
    );
    let foot = if ui.mode == Mode::Note {
        format!(
            "note> {}█   Enter keeps it (empty clears), Esc cancels",
            ui.input
        )
    } else if notice.is_empty() {
        CHUNK_FOOTER.to_owned()
    } else {
        notice.to_owned()
    };

    out.extend((0..height).map(|offset| {
        body.get(ui.top.saturating_add(offset))
            .cloned()
            .unwrap_or_default()
    }));
    out.push(if !notice.is_empty() && ui.mode != Mode::Note {
        bold(&foot)
    } else {
        dim(&foot)
    });

    out.iter().map(|line| clip_ansi(line, cols)).collect()
}
