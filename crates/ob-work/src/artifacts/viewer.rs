//! `artifacts viewer`: the tty loop of the artifacts overlay. The artifacts on the left third, the chosen one rendered on the right.
//! Twin of `src/artifacts-viewer-run.ts` and the pure half of `src/artifacts-view.ts`.

use std::fmt::Write as _;
use std::time::Duration;

use super::markdown::render_markdown;
use super::scan::{Artifact, Dirs, Kind, artifact_text, scan_artifacts};
use super::text::len16;
use crate::tty::Terminal;
use crate::tty::input::{Input, decode};
use crate::tty::style::{Color, ESC, bold, cell, clip_ansi, colorize, dim, inverse};

const LEGEND: &str = "j/k scroll  space/b page  n/p artifact  w this ws/all  r refresh  q close";
const EMPTY: &str = "nothing yet: plans, handoffs, reviews and registered content show here";

/// How long the loop waits for a key before it looks at the terminal's size again.
const TICK: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct ViewState {
    pub sel: i64,
    /// First line of the document in the window.
    pub top: i64,
    /// Whether the list spans every workspace.
    pub all: bool,
}

#[derive(Clone, Copy)]
pub(super) struct ViewCtx {
    pub count: i64,
    pub doc_lines: i64,
    pub height: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Quit,
    Reload,
    Scope,
    None,
}

fn count_of(len: usize) -> i64 {
    i64::try_from(len).unwrap_or(i64::MAX)
}

const fn kind_color(kind: Kind) -> Color {
    match kind {
        Kind::Plan => Color::Blue,
        Kind::TestPlan => Color::Cyan,
        Kind::Handoff => Color::Purple,
        Kind::Review => Color::Yellow,
        Kind::PrBody => Color::Green,
        Kind::Check | Kind::Scratch => Color::Grey,
    }
}

#[derive(Clone, Copy)]
pub(super) struct RowStyle {
    pub with_ws: bool,
    pub selected: bool,
}

/// One list row: age, kind, then the title (with the workspace first when `with_ws`).
pub(super) fn list_row(artifact: &Artifact, width: usize, now: f64, style: RowStyle) -> String {
    let RowStyle { with_ws, selected } = style;
    let kind = colorize(&cell(artifact.kind.name(), 9), kind_color(artifact.kind));
    let place = if with_ws {
        format!("{} · ", artifact.ws)
    } else {
        String::new()
    };
    let text = format!(
        "{} {kind} {place}{}",
        cell(&super::ago(artifact.at, now), 3),
        artifact.title
    );
    let row = clip_ansi(&text, width);

    if selected {
        inverse(&row.replace("\u{1b}[0m", "\u{1b}[0m\u{1b}[7m"))
    } else {
        row
    }
}

/// One input applied to the viewer. Pure.
pub(super) fn view_step(state: ViewState, input: &Input, ctx: ViewCtx) -> (ViewState, Action) {
    let max_top = ctx.doc_lines.saturating_sub(ctx.height).max(0);
    let scroll = |to: i64| {
        (
            ViewState {
                top: to.clamp(0, max_top),
                ..state
            },
            Action::None,
        )
    };
    let pick = |to: i64| {
        (
            ViewState {
                sel: to.clamp(0, ctx.count.saturating_sub(1).max(0)),
                top: 0,
                ..state
            },
            Action::None,
        )
    };
    let bare = |action: Action| (state, action);
    let page = ctx.height.saturating_sub(1);
    let half = ctx.height.div_euclid(2);
    let key = match input {
        Input::Wheel(lines) => return scroll(state.top.saturating_add(*lines)),
        Input::Key(key) => key.as_str(),
        Input::Click { .. } | Input::Drag { .. } | Input::Release { .. } => {
            return bare(Action::None);
        }
    };

    match key {
        "q" | "ctrl-c" | "escape" => bare(Action::Quit),
        "j" | "down" => scroll(state.top.saturating_add(1)),
        "k" | "up" => scroll(state.top.saturating_sub(1)),
        " " | "pgdn" => scroll(state.top.saturating_add(page)),
        "b" | "pgup" => scroll(state.top.saturating_sub(page)),
        "halfdown" => scroll(state.top.saturating_add(half)),
        "halfup" => scroll(state.top.saturating_sub(half)),
        "g" | "home" => scroll(0),
        "G" | "end" => scroll(max_top),
        "n" | "J" | "tab" => pick(state.sel.saturating_add(1)),
        "p" | "K" => pick(state.sel.saturating_sub(1)),
        "w" => (
            ViewState {
                all: !state.all,
                sel: 0,
                top: 0,
            },
            Action::Scope,
        ),
        "r" => bare(Action::Reload),
        _ => bare(Action::None),
    }
}

fn left_width(cols: usize) -> usize {
    (cols / 3).max(24)
}

fn right_width(cols: usize) -> usize {
    cols.saturating_sub(left_width(cols)).saturating_sub(3)
}

/// JavaScript's `padEnd`: by UTF-16 length, escape sequences counted.
fn pad_end(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(len16(text))))
}

struct Screen<'a> {
    ws: Option<&'a str>,
    state: ViewState,
    list: &'a [Artifact],
    doc: &'a [String],
}

impl Screen<'_> {
    fn chosen(&self) -> Option<&Artifact> {
        usize::try_from(self.state.sel)
            .ok()
            .and_then(|at| self.list.get(at))
    }

    /// The whole frame for a terminal of `cols` by `rows`.
    fn frame(&self, cols: usize, rows: usize, now: f64) -> String {
        let left = left_width(cols);
        let right = right_width(cols);
        let body = rows.saturating_sub(2).max(1);
        let body_i = count_of(body);
        let list_top = (self.state.sel.saturating_sub(body_i.div_euclid(2)))
            .min(count_of(self.list.len()).saturating_sub(body_i))
            .max(0);
        let mut out = String::new();
        let mut row = |line: usize, text: &str, other: &str| {
            write!(
                out,
                "{ESC}[{};1H{}{}{}{ESC}[K",
                line.saturating_add(1),
                pad_end(&clip_ansi(text, left), left),
                dim(" │ "),
                clip_ansi(other, right)
            )
            .unwrap_or_default();
        };
        let place = if self.state.all {
            "all workspaces"
        } else {
            self.ws.unwrap_or("all workspaces")
        };
        let title = self.chosen().map_or_else(String::new, |chosen| {
            format!(
                "{}{}",
                bold(&chosen.title),
                dim(&format!(
                    "  {} · {} · {}",
                    chosen.kind.name(),
                    chosen.source,
                    chosen.ws
                ))
            )
        });

        row(
            0,
            &bold(&format!(" Artifacts ({}) · {place}", self.list.len())),
            &title,
        );

        for at in 0..body {
            let listed = usize::try_from(list_top)
                .ok()
                .and_then(|top| self.list.get(top.saturating_add(at)));
            let selected = count_of(at).saturating_add(list_top) == self.state.sel;
            let left_text = listed.map_or_else(String::new, |artifact| {
                list_row(
                    artifact,
                    left,
                    now,
                    RowStyle {
                        with_ws: self.state.all,
                        selected,
                    },
                )
            });
            let line = usize::try_from(self.state.top)
                .ok()
                .and_then(|top| self.doc.get(top.saturating_add(at)));
            let right_text = match line {
                Some(text) => text.clone(),
                None if self.list.is_empty() && at == 0 => dim(EMPTY),
                None => String::new(),
            };

            row(at.saturating_add(1), &left_text, &right_text);
        }

        let legend: String = LEGEND.chars().take(cols).collect();

        write!(out, "{ESC}[{rows};1H{}{ESC}[K", dim(&legend)).unwrap_or_default();
        out
    }
}

struct Viewer<'a> {
    dirs: &'a Dirs<'a>,
    ws: Option<&'a str>,
    start_id: Option<&'a str>,
    state: ViewState,
    list: Vec<Artifact>,
    doc: Vec<String>,
}

impl Viewer<'_> {
    fn render(&mut self, cols: usize) {
        let chosen = usize::try_from(self.state.sel)
            .ok()
            .and_then(|at| self.list.get(at));

        self.doc = chosen.map_or_else(Vec::new, |artifact| {
            render_markdown(
                &artifact_text(artifact),
                cols.saturating_sub(left_width(cols)).saturating_sub(3),
            )
        });
    }

    fn reload(&mut self, cols: usize) {
        let keep = usize::try_from(self.state.sel)
            .ok()
            .and_then(|at| self.list.get(at))
            .map(|artifact| artifact.id.clone());

        self.list = scan_artifacts(self.dirs, if self.state.all { None } else { self.ws });

        let found = keep
            .as_ref()
            .and_then(|id| self.list.iter().position(|artifact| artifact.id == *id));
        let wanted = match (self.start_id, &keep) {
            (Some(wanted), None) => self.list.iter().position(|artifact| {
                artifact.id == wanted || format!("{}:{}", artifact.ws, artifact.id) == wanted
            }),
            _ => None,
        };

        self.state = ViewState {
            sel: count_of(found.or(wanted).unwrap_or(0)),
            top: if found.is_some() { self.state.top } else { 0 },
            ..self.state
        };
        self.render(cols);
    }
}

/// Run the viewer over `terminal` until the user closes it or input ends.
pub(super) fn run_viewer(
    terminal: &mut dyn Terminal,
    dirs: &Dirs<'_>,
    ws: Option<&str>,
    start_id: Option<&str>,
    clock: &dyn Fn() -> f64,
) {
    let mut viewer = Viewer {
        dirs,
        ws,
        start_id,
        state: ViewState {
            sel: 0,
            top: 0,
            all: ws.is_none(),
        },
        list: Vec::new(),
        doc: Vec::new(),
    };
    let mut last = String::new();
    let mut size = terminal.size();

    viewer.reload(size.0);

    loop {
        let frame = Screen {
            ws,
            state: viewer.state,
            list: &viewer.list,
            doc: &viewer.doc,
        }
        .frame(size.0, size.1, clock());

        if frame != last {
            terminal.write(&frame);
            last = frame;
        }

        let Some(bytes) = terminal.read(TICK) else {
            return;
        };

        if terminal.size() != size {
            size = terminal.size();
            last.clear();
            viewer.render(size.0);
        }

        for input in decode(&String::from_utf8_lossy(&bytes)) {
            let ctx = ViewCtx {
                count: count_of(viewer.list.len()),
                doc_lines: count_of(viewer.doc.len()),
                height: count_of(size.1.saturating_sub(2).max(1)),
            };
            let (next, action) = view_step(viewer.state, &input, ctx);
            let picked = next.sel != viewer.state.sel;

            viewer.state = next;

            match action {
                Action::Quit => return,
                Action::Reload | Action::Scope => viewer.reload(size.0),
                Action::None if picked => viewer.render(size.0),
                Action::None => {}
            }
        }
    }
}
