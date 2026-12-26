//! One running viewer: state, handlers, frame. The terminal is behind `Term`, so tests feed keys and read frames.

use std::fmt::Write as _;
use std::time::Duration;

use crate::diff::{LOCK_WAIT, read_focus};
use crate::diff_panel::{CLOSED, Event, State, parse, store};

use super::data::{
    Deps, Doc, LoadedFile, build_doc, empty_message, focused_summary, load_files, visible_files,
};
use super::input::{Input, decode};
use super::panel_data::load_panel;
use super::select::{Cell, Selection, paint_selection, selected_cols, selected_text, shift_cols};
use super::step::{
    Action, Column, Context, Layout, ViewerFile, ViewerState, Widths, footer, jump, list_row,
    list_top_for, step, summary_lines, widths,
};
use super::term::{
    ENTER_SCREEN, FRAME_END, FRAME_START, LEAVE_SCREEN, RESET, bold, clip_ansi, copy_sequence, dim,
    fit,
};
use super::view::{self, DiffView, Numstat, Switch, header_line};

/// How often the viewer looks at the diff-focus, diff-view and panel files.
const FOCUS_POLL: Duration = Duration::from_millis(500);

/// `FOCUS_POLL` in milliseconds.
const FOCUS_POLL_MS: i64 = 500;

/// A panel with no key for this long closes itself.
const PANEL_IDLE_MS: i64 = 30_000;

const PANEL_FOOTER: &str = " \u{2191}\u{2193} file  j/k wheel scroll  Esc or the button again closes  (closes itself after 30 s idle)";

const RED: &str = "\u{1b}[31m";

/// What the terminal gave the loop.
pub(super) enum Wake {
    Input(String),
    Idle,
    /// The input ended.
    Closed,
}

/// Which way to look through the recent paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seek {
    /// Older, until one still has a change.
    Next,
    /// Newer, until one still has a change.
    Previous,
    /// That path alone.
    Exactly,
}

/// The terminal under the viewer.
pub(super) trait Term {
    /// Columns and rows.
    fn size(&self) -> (usize, usize);
    fn write(&mut self, text: &str);
    /// What arrives within `wait`.
    fn next(&mut self, wait: Duration) -> Wake;
    fn now_ms(&self) -> i64;
}

pub(super) struct Session<'a, T: Term> {
    deps: &'a Deps<'a>,
    term: T,
    column: Column,
    layout: Layout,
    view: DiffView,
    files: Vec<LoadedFile>,
    doc: Doc,
    summary: Vec<String>,
    failed: Vec<String>,
    state: ViewerState,
    last: String,
    seen_seq: f64,
    /// Which of the focus file's recent paths the diff shows: 0 is the newest.
    recent_at: usize,
    /// The panel as the viewer last applied it; the idle clock is the viewer's own, so a key costs no write.
    panel: State,
    /// Where the covered diff stood while the panel is open, put back on close.
    saved: Option<ViewerState>,
    panel_title: String,
    /// The mouse selection in screen cells, kept (inverted) until the next input; `dragging` while the button is down.
    selection: Option<Selection>,
    dragging: bool,
    /// The right column's text as last drawn, row by row: what a selection copies.
    drawn: Vec<String>,
    /// What the last copy did, shown in the footer until the next input.
    note: String,
    size: (usize, usize),
    /// When the files are next looked at, whatever input arrives meanwhile.
    next_poll: i64,
}

const fn seq_of(state: &State) -> i64 {
    match state {
        State::Closed { seq } | State::Open { seq, .. } => *seq,
    }
}

impl<'a, T: Term> Session<'a, T> {
    pub(super) fn new(deps: &'a Deps<'a>, term: T, column: Column) -> Self {
        let meta = deps.meta();
        let size = term.size();

        Self {
            deps,
            term,
            column,
            layout: if column == Column::Tab {
                Layout::Inline
            } else {
                Layout::Split
            },
            view: view::read(&meta, deps.ws).unwrap_or_default(),
            files: Vec::new(),
            doc: Doc::default(),
            summary: Vec::new(),
            failed: Vec::new(),
            state: ViewerState {
                sel: 0,
                top: 0,
                list_top: 0,
                summary: false,
            },
            last: String::new(),
            seen_seq: read_focus(&meta, deps.ws).map_or(0.0, |(seq, _)| seq),
            recent_at: 0,
            panel: CLOSED,
            saved: None,
            panel_title: String::new(),
            selection: None,
            dragging: false,
            drawn: Vec::new(),
            note: String::new(),
            size,
            next_poll: 0,
        }
    }

    fn body(&self) -> usize {
        self.size.1.saturating_sub(2).max(1)
    }

    fn right_width(&self) -> usize {
        widths(self.size.0, self.layout).right
    }

    fn read_panel(&self) -> State {
        std::fs::read_to_string(
            self.deps
                .meta()
                .join("diff-panel")
                .join(format!("{}.json", self.deps.ws)),
        )
        .ok()
        .and_then(|raw| parse(&raw).ok())
        .unwrap_or(CLOSED)
    }

    fn entries(&self) -> Vec<ViewerFile> {
        self.files
            .iter()
            .map(|loaded| loaded.entry.clone())
            .collect()
    }

    /// Read git again and rebuild the lines; the chosen file stays chosen when it is still there.
    fn reload(&mut self) {
        self.selection = None;
        self.dragging = false;

        if self.saved.is_some() {
            return self.load_panel_doc();
        }
        let chosen = self
            .files
            .get(self.state.sel)
            .map(|loaded| loaded.entry.label.clone());
        let loaded = load_files(self.deps, &self.view);
        let stats = focused_summary(&loaded.files);

        self.failed = loaded.failed;
        self.files = visible_files(loaded.files, &self.view);
        self.doc = build_doc(
            self.deps,
            &self.files,
            &self.view,
            self.right_width(),
            self.layout,
        );
        self.summary = summary_lines(&self.entries(), &self.view, &stats, self.deps.clock);

        let sel = chosen
            .and_then(|label| {
                self.files
                    .iter()
                    .position(|loaded| loaded.entry.label == label)
            })
            .unwrap_or(0);
        let body = self.body();
        let top = self
            .doc
            .starts
            .get(sel)
            .copied()
            .unwrap_or(0)
            .min(self.doc.lines.len().saturating_sub(body));

        self.state = ViewerState {
            sel,
            top: if self.state.summary { 0 } else { top },
            list_top: list_top_for(sel, 0, body, self.files.len()),
            summary: self.state.summary,
        };
    }

    /// Read the panel's target again and lay it out: focused whatever the view says, since an edit's hunk has no full-file form.
    fn load_panel_doc(&mut self) {
        let State::Open { target, .. } = &self.panel else {
            return;
        };
        let panel = load_panel(self.deps, target);
        let view = DiffView {
            full: false,
            ..self.view
        };

        self.panel_title = panel.title;
        self.failed = panel.loaded.failed;
        self.files = panel.loaded.files;
        self.doc = build_doc(
            self.deps,
            &self.files,
            &view,
            self.right_width(),
            self.layout,
        );
        self.summary = Vec::new();
        self.state = ViewerState {
            sel: 0,
            top: 0,
            list_top: 0,
            summary: false,
        };
    }

    /// The panel opened (or moved to another target): keep what is shown and show it.
    fn enter_panel(&mut self, next: State) {
        if self.saved.is_none() {
            self.saved = Some(self.state);
        }
        self.panel = match next {
            State::Open { target, seq, .. } => State::Open {
                target,
                seq,
                last_input_at: self.term.now_ms(),
            },
            closed @ State::Closed { .. } => closed,
        };
        self.load_panel_doc();
        self.last.clear();
    }

    /// The panel closed: the covered diff comes back as it was.
    fn leave_panel(&mut self) {
        let covered = self.saved.take();

        self.panel_title.clear();
        self.panel = self.read_panel();
        self.last.clear();
        self.reload();

        if let Some(covered) = covered {
            self.state = ViewerState {
                list_top: list_top_for(covered.sel, 0, self.body(), self.files.len()),
                ..covered
            };
        }

        // an agent's edits meanwhile were held: jump to the newest
        self.follow_focus();
    }

    /// Apply the panel file: open, retarget or close as it says; after the idle time with no key, close it.
    fn follow_panel(&mut self) {
        let now = self.read_panel();
        let open = matches!(now, State::Open { .. });

        if open && (self.saved.is_none() || seq_of(&now) != seq_of(&self.panel)) {
            self.enter_panel(now);
            self.draw();
        } else if !open && self.saved.is_some() {
            self.leave_panel();
            self.draw();
        } else if self.saved.is_some() {
            self.tick_panel();
        }
    }

    fn close_panel(&mut self) {
        // a close that was not stored leaves the panel open, or the next poll would reopen it
        if store(
            &self.deps.meta(),
            self.deps.ws,
            Event::Close { seq: None },
            LOCK_WAIT,
        )
        .is_ok()
        {
            self.leave_panel();
        } else {
            "could not close the panel. Try again".clone_into(&mut self.note);
        }
    }

    fn tick_panel(&mut self) {
        let State::Open { last_input_at, .. } = self.panel else {
            return;
        };

        if self.term.now_ms().saturating_sub(last_input_at) >= PANEL_IDLE_MS {
            self.close_panel();
            self.draw();
        }
    }

    fn ctx(&self) -> Context<'_> {
        Context {
            starts: &self.doc.starts,
            doc_lines: self.doc.lines.len(),
            summary_lines: self.summary.len(),
            height: self.body(),
            list_width: widths(self.size.0, self.layout).list,
        }
    }

    /// Show the recent path at `from` or the next one that still has a change (`only_this`: that path alone); false when none has.
    fn show_recent(&mut self, from: usize, seek: Seek) -> bool {
        let absolute: Vec<String> = self.files.iter().map(LoadedFile::absolute).collect();
        let recent =
            read_focus(&self.deps.meta(), self.deps.ws).map_or_else(Vec::new, |(_, recent)| recent);
        let mut at = Some(from);

        while let Some(index) = at {
            let Some(path) = recent.get(index) else {
                break;
            };

            if let Some(found) = absolute.iter().position(|candidate| candidate == path) {
                self.recent_at = index;
                self.state = jump(&self.state, &self.ctx(), found);

                return true;
            }

            at = match seek {
                Seek::Exactly => return false,
                Seek::Next => index.checked_add(1),
                Seek::Previous => index.checked_sub(1),
            };
        }

        false
    }

    /// An agent changed a file: read git again and jump to it.
    fn follow_focus(&mut self) {
        let Some((seq, _)) = read_focus(&self.deps.meta(), self.deps.ws) else {
            return;
        };

        // while the panel is open an edit does not move the screen; the sequence stays, so the newest applies on close
        if self.saved.is_some() || seq.to_bits() == self.seen_seq.to_bits() {
            return;
        }
        self.seen_seq = seq;
        self.reload();
        self.state.summary = false;
        self.recent_at = 0;
        self.show_recent(0, Seek::Exactly);
        self.last.clear();
        self.draw();
    }

    /// The view file changed under the viewer (the turns panel picked a turn): show that view.
    fn follow_view(&mut self) {
        let now = view::read(&self.deps.meta(), self.deps.ws).unwrap_or_default();

        if self.saved.is_some() || now.same(&self.view) {
            return;
        }
        self.view = now;
        self.last.clear();
        self.state.summary = false;
        self.reload();
        self.draw();
    }

    fn panel_head(&self) -> String {
        let title = bold(&format!("panel \u{b7} {}", self.panel_title));

        if let Some(first) = self.failed.first() {
            return format!("{title} {RED}\u{b7} {first}{RESET}");
        }
        let (added, removed) = self.files.iter().fold((0_usize, 0_usize), |sum, loaded| {
            (
                sum.0.saturating_add(loaded.entry.added),
                sum.1.saturating_add(loaded.entry.removed),
            )
        });
        let count = self.files.len();

        format!(
            "{title}{}",
            dim(&format!(
                " \u{b7} {count} file{} +{added} \u{2212}{removed}",
                if count == 1 { "" } else { "s" }
            ))
        )
    }

    fn base_head(&self) -> String {
        if self.saved.is_some() {
            return self.panel_head();
        }

        if self.files.is_empty() {
            return self
                .failed
                .first()
                .cloned()
                .unwrap_or_else(|| empty_message(self.deps, &self.view));
        }
        let stat = self.files.iter().fold(Numstat::default(), |sum, loaded| {
            sum.plus(Numstat {
                files: 1,
                added: loaded.entry.added,
                deleted: loaded.entry.removed,
            })
        });

        header_line(&self.view, stat, None, self.deps.clock)
    }

    fn head(&self) -> String {
        let base = self.base_head();

        match self.failed.first() {
            Some(first) if !self.files.is_empty() => {
                let count = self.failed.len();

                format!(
                    "{base} {RED}\u{b7} {count} repo{} failed: {first}{RESET}",
                    if count > 1 { "s" } else { "" }
                )
            }
            _ => base,
        }
    }

    /// The list column and its divider for screen row `y`; the inline layout has none.
    fn list_cell(&self, row: usize, list: usize) -> String {
        if self.layout != Layout::Split {
            return String::new();
        }
        let at = self.state.list_top.saturating_add(row).saturating_sub(1);
        let cell = if row == 0 {
            bold(&fit(&format!(" Files ({})", self.files.len()), list))
        } else if let Some(loaded) = self.files.get(at) {
            list_row(
                &loaded.entry,
                at == self.state.sel && !self.state.summary,
                list,
            )
        } else {
            " ".repeat(list)
        };

        format!("{cell}{}", dim("\u{2502}"))
    }

    fn draw(&mut self) {
        let (cols, rows) = self.size;
        let Widths { list, right } = widths(cols, self.layout);
        let shown = if self.state.summary {
            &self.summary
        } else {
            &self.doc.lines
        };
        let offset = if self.layout == Layout::Split {
            list.saturating_add(1)
        } else {
            0
        };
        let mut out = String::from(FRAME_START);
        let mut drawn = Vec::new();

        for row in 0..=self.body() {
            let text = if row == 0 {
                self.head()
            } else {
                shown
                    .get(self.state.top.saturating_add(row).saturating_sub(1))
                    .cloned()
                    .unwrap_or_default()
            };
            let clipped = clip_ansi(&text, right);
            let cell = selected_cols(self.selection.as_ref(), row).map_or_else(
                || clipped.clone(),
                |range| {
                    let (from, to) = shift_cols(range, offset);

                    paint_selection(&clipped, from, to)
                },
            );

            write!(
                out,
                "\u{1b}[{};1H{}{cell}\u{1b}[K",
                row.saturating_add(1),
                self.list_cell(row, list)
            )
            .unwrap_or_default();
            drawn.push(clipped);
        }
        self.drawn = drawn;

        let foot = if self.note.is_empty() {
            if self.saved.is_some() {
                PANEL_FOOTER.to_owned()
            } else {
                footer(&self.view, self.state.summary, self.column)
            }
        } else {
            self.note.clone()
        };

        write!(out, "\u{1b}[{rows};1H{}\u{1b}[K", dim(&fit(&foot, cols))).unwrap_or_default();
        out.push_str(FRAME_END);

        if out == self.last {
            return;
        }
        self.term.write(&out);
        self.last = out;
    }

    /// A drag or release extends the mouse selection; a release copies it.
    fn drag_select(&mut self, col: usize, row: usize, release: bool, offset: usize) {
        let Some(selection) = self.selection.filter(|_| self.dragging) else {
            return;
        };
        let next = Selection {
            from: selection.from,
            to: Cell {
                col: offset.max(col),
                row,
            },
        };

        self.selection = Some(next);

        if !release {
            return;
        }
        self.dragging = false;
        let text = if next.from == next.to {
            String::new()
        } else {
            selected_text(&self.drawn, &next, offset)
        };

        if text.is_empty() {
            self.selection = None;

            return;
        }
        self.term.write(&copy_sequence(&text));
        let count = text.chars().count();

        self.note = format!(
            " copied {count} character{}",
            if count == 1 { "" } else { "s" }
        );
    }

    /// The action of an input on the diff itself. True when the viewer quit.
    fn viewer_action(&mut self, action: Option<Action>) -> bool {
        match action {
            Some(Action::Quit) if self.column == Column::Overlay => return true,
            Some(Action::Quit | Action::Refresh) => self.reload(),
            Some(Action::Older) => {
                self.show_recent(self.recent_at.saturating_add(1), Seek::Next);
            }
            Some(Action::Newer) => {
                if let Some(from) = self.recent_at.checked_sub(1) {
                    self.show_recent(from, Seek::Previous);
                }
            }
            Some(switch @ (Action::Mode | Action::Scope | Action::Context)) => {
                let next = self.view.toggled(match switch {
                    Action::Mode => Switch::Mode,
                    Action::Scope => Switch::Scope,
                    Action::Context
                    | Action::Quit
                    | Action::Refresh
                    | Action::Older
                    | Action::Newer => Switch::Context,
                });

                if view::write(&self.deps.meta(), self.deps.ws, &next) {
                    self.view = next;
                    self.last.clear();
                    self.reload();
                } else {
                    "could not save the view setting".clone_into(&mut self.note);
                }
            }
            None => {}
        }

        false
    }

    /// An input while the panel is open: it counts as activity, and Esc, q and ctrl-c close the panel, not the viewer under it.
    fn panel_input(&mut self, action: Option<Action>) {
        let now = self.term.now_ms();

        if let State::Open { last_input_at, .. } = &mut self.panel {
            *last_input_at = now;
        }

        match action {
            Some(Action::Quit) => self.close_panel(),
            Some(Action::Refresh) => self.reload(),
            _ => {}
        }
    }

    /// One decoded input. True when the viewer closed and the rest of the batch is moot.
    fn handle(&mut self, input: &Input) -> bool {
        let offset = if self.layout == Layout::Split {
            widths(self.size.0, self.layout).list.saturating_add(1)
        } else {
            0
        };

        match input {
            Input::Drag { col, row } | Input::Release { col, row } => {
                self.drag_select(*col, *row, matches!(input, Input::Release { .. }), offset);

                return false;
            }
            Input::Click { col, row } if *col >= offset => {
                let at = Cell {
                    col: *col,
                    row: *row,
                };

                self.note.clear();
                self.selection = Some(Selection { from: at, to: at });
                self.dragging = true;
            }
            Input::Key(_) | Input::Wheel(_) | Input::Click { .. } => {
                // any input but the selection's own ends it and its note
                self.selection = None;
                self.dragging = false;
                self.note.clear();
            }
        }
        let next = step(&self.state, input, &self.ctx());

        self.state = next.state;

        if self.saved.is_some() {
            self.panel_input(next.action);

            return false;
        }

        self.viewer_action(next.action)
    }

    fn start(&mut self) {
        self.term.write(ENTER_SCREEN);
        self.reload();
        self.show_recent(0, Seek::Next);

        // a panel opened before the viewer: its button respawned the column into this
        let first = self.read_panel();

        if matches!(first, State::Open { .. }) {
            self.enter_panel(first);
        }
        self.draw();
    }

    /// A batch of input; true when the viewer closed.
    fn on_input(&mut self, text: &str) -> bool {
        if decode(text).iter().any(|input| self.handle(input)) {
            return true;
        }
        self.draw();

        false
    }

    /// Looks at the panel, focus and view files when the input went quiet or the poll is due: steady key repeat must not hold it off.
    fn poll(&mut self, idle: bool) {
        let now = self.term.now_ms();

        if !idle && now < self.next_poll {
            return;
        }
        self.next_poll = now.saturating_add(FOCUS_POLL_MS);
        self.follow_panel();
        self.follow_focus();
        self.follow_view();
    }

    /// Run until the overlay is closed or the input ends.
    pub(super) fn run(mut self) {
        self.start();

        loop {
            let idle = match self.term.next(FOCUS_POLL) {
                Wake::Closed => break,
                Wake::Idle => true,
                Wake::Input(text) if self.on_input(&text) => break,
                Wake::Input(_) => false,
            };

            self.poll(idle);
            let size = self.term.size();

            if size != self.size {
                self.size = size;
                self.last.clear();
                self.reload();
                self.draw();
            }
        }
        self.term.write(LEAVE_SCREEN);
    }
}
