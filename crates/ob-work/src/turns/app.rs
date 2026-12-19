//! The running turns pane (`TurnsApp` in `src/turns-run.ts`).
//!
//! What it shows, where the cursor is, and what a key does. Everything it reads or changes outside itself goes through [`Host`], so a
//! test drives it with a scripted terminal and a fake host.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::time::Duration;

use crate::tty::Terminal;
use crate::tty::input::{Input, decode};
use crate::tty::style::text_width;

use super::model::{
    DiffTarget, Record, RingTurn, Row, Sel, TurnEntry, TurnFile, TurnsKey, TurnsState, entries_of,
    key_of_row, rows_of, selected_index, step_turns, target_of, top_for,
};
use super::render::{HEADER_ROWS, PaneSize, View, categories, strip_sgr, turns, wanted_rows};

/// How often the pane looks at the ring and the history for a change.
const POLL_MS: u64 = 1_000;

/// How often the pane looks at the size of its terminal and at its input.
const TICK_MS: u64 = 250;

/// The rows the "Turn categories" panel asks for.
const CATEGORIES_ROWS: usize = 12;

/// The text shown when no turn has run yet.
const EMPTY: &str = "  no turns yet: they appear once the agent has been prompted";

/// Not worth a note: the pane keeps working without it.
fn ignore<T>(_outcome: T) {}

/// A switch of the diff pane's view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Mode,
    Context,
}

/// What the pane reads and changes outside itself.
pub trait Host {
    /// The workspace's turn ring, oldest first.
    fn ring(&self) -> Vec<RingTurn>;
    /// The history records at or after `since`.
    fn records(&self, since: u64) -> Vec<Record>;
    fn now_ms(&self) -> u64;
    /// `HH:MM:SS` in local time.
    fn clock(&self, ms: u64) -> String;
    /// A text that changes when the ring or the history file does.
    fn signature(&self) -> String;
    /// Whether the pane's tab is the one on screen (or the multiplexer cannot say).
    fn focused(&self) -> bool;
    /// Point the diff column at a turn (`None`: the newest, which follows the live one), keeping its mode.
    fn show_turn(&self, at: Option<u64>);
    /// Hand the diff column a file (repo, path) to jump to.
    fn focus_file(&self, repo: &str, path: &str);
    fn toggle(&self, switch: Switch);
    /// Open the turn in the editor; the note for the footer.
    fn open_editor(&self, turn: &TurnEntry, picked: Option<&TurnFile>) -> String;
    /// Open the diff overlay; a note when it could not.
    fn open_overlay(&self) -> Option<String>;
    fn focus_diff_pane(&self);
    /// Ask for `rows` rows for this pane; whether it took.
    fn want_rows(&self, rows: usize) -> bool;
}

/// The pane's state.
#[derive(Debug)]
pub struct App<'host> {
    host: &'host dyn Host,
    entries: Vec<TurnEntry>,
    state: TurnsState,
    top: usize,
    note: Option<String>,
    signature: String,
    /// The cursor is on the newest turn: a new turn takes it, so the panel keeps following the agent.
    follow_newest: bool,
    applied_file: Option<String>,
    /// The "Turn categories" panel is showing in place of the turn list.
    categories: bool,
    wanted_rows: Option<usize>,
    /// Wipe the screen on the next frame: tmux keeps old cells where a pane grows.
    wipe: bool,
    last_frame: String,
    last_size: (usize, usize),
}

impl std::fmt::Debug for dyn Host + '_ {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Host")
    }
}

/// `rows` as one frame: row `index` at line `index + 1`, each padded to `width` so it overwrites what a longer one left.
#[must_use]
pub fn frame(rows: &[String], height: usize, width: usize) -> String {
    let mut out = String::new();

    for line in 0..height {
        let row = rows.get(line).map_or("", String::as_str);
        let short = width.saturating_sub(text_width(&strip_sgr(row)));
        let reset = if row.contains('\u{1b}') && short > 0 {
            "\u{1b}[0m"
        } else {
            ""
        };

        ignore(write!(
            out,
            "\u{1b}[{};1H{row}{reset}{}",
            line.saturating_add(1),
            " ".repeat(short)
        ));
    }

    out
}

impl<'host> App<'host> {
    #[must_use]
    pub fn new(host: &'host dyn Host) -> Self {
        Self {
            host,
            entries: Vec::new(),
            state: TurnsState::default(),
            top: 0,
            note: None,
            signature: String::new(),
            follow_newest: true,
            applied_file: None,
            categories: false,
            wanted_rows: None,
            wipe: false,
            last_frame: String::new(),
            last_size: (0, 0),
        }
    }

    fn rows(&self) -> Vec<Row<'_>> {
        rows_of(&self.entries, &self.state.expanded, &|ms| {
            self.host.clock(ms)
        })
    }

    /// Point the diff column at the selection.
    fn apply(&mut self) {
        let target = {
            let rows = self.rows();

            target_of(&rows, self.state.sel.as_ref(), &self.entries)
        };
        let Some(DiffTarget { at, file: picked }) = target else {
            return;
        };

        self.host.show_turn(at);

        if let Some(found) = picked {
            let key = format!("{}/{}", found.repo, found.path);

            if self.applied_file.as_deref() != Some(key.as_str()) {
                self.host.focus_file(&found.repo, &found.path);
            }

            self.applied_file = Some(key);
        } else {
            self.applied_file = None;
        }
    }

    fn load(&mut self) {
        let ring = self.host.ring();
        let now = self.host.now_ms();
        let since = ring.first().map_or(now, |turn| turn.at);

        self.entries = entries_of(&ring, &self.host.records(since), now);

        // a file row of the newest turn stays selected while the turn runs; a newer turn takes the cursor
        if let Some(newest) = self.entries.first()
            && self.follow_newest
            && self.state.sel.as_ref().map(|sel| sel.at) != Some(newest.at)
        {
            self.state.sel = Some(Sel {
                at: newest.at,
                file: None,
            });
        }
    }

    fn lines(&self, size: PaneSize) -> Vec<String> {
        if self.entries.is_empty() {
            return vec![String::new(), EMPTY.to_owned()];
        }

        if self.categories {
            return categories(&self.entries, size.width, size.height);
        }

        let rows = self.rows();

        turns(
            &rows,
            &self.state,
            &View {
                size,
                top: self.top,
                note: self.note.as_deref(),
            },
            &|ms| self.host.clock(ms),
        )
    }

    /// The frame for the terminal's size, when it differs from the last one painted.
    fn draw(&mut self, term: &mut dyn Terminal) {
        let (cols, rows) = term.size();
        let size = PaneSize {
            width: cols,
            height: rows,
        };
        let (count, selected) = {
            let all = self.rows();

            (all.len(), selected_index(&all, self.state.sel.as_ref()))
        };
        let want = if self.categories {
            CATEGORIES_ROWS
        } else {
            wanted_rows(if self.entries.is_empty() { 1 } else { count })
        };

        // remembered only once it took, so a call that could not (no client attached yet) is made again by the next draw
        if self.wanted_rows != Some(want) && self.host.want_rows(want) {
            self.wanted_rows = Some(want);
        }

        let body = rows.saturating_sub(HEADER_ROWS).saturating_sub(1).max(1);

        self.top = top_for(selected, self.top, body, count);

        let painted = format!(
            "{}{}",
            if self.wipe { "\u{1b}[2J" } else { "" },
            frame(&self.lines(size), rows, cols)
        );

        self.wipe = false;
        self.last_size = (cols, rows);

        if painted != self.last_frame {
            term.write(&painted);
            self.last_frame = painted;
        }
    }

    fn selected(&self) -> Option<(TurnEntry, Option<TurnFile>)> {
        let rows = self.rows();

        rows.get(selected_index(&rows, self.state.sel.as_ref()))
            .map(|row| {
                (
                    row.turn().clone(),
                    match row {
                        Row::File { file, .. } => Some((*file).clone()),
                        Row::Turn { .. } | Row::Detail { .. } => None,
                    },
                )
            })
    }

    /// A movement or expand key: moves the cursor and points the diff at it.
    fn step(&mut self, key: &str, action: TurnsKey) {
        let next = {
            let rows = self.rows();
            let on_file = rows
                .get(selected_index(&rows, self.state.sel.as_ref()))
                .is_some_and(|row| matches!(row, Row::File { .. }));

            // Enter on a file row (re)points the diff at it; on a turn it expands
            let next = if key == "enter" && on_file {
                self.state.clone()
            } else {
                step_turns(&self.state, &rows, action)
            };
            let after = rows_of(&self.entries, &next.expanded, &|ms| self.host.clock(ms));
            let follow = target_of(&after, next.sel.as_ref(), &self.entries)
                .is_none_or(|target| target.at.is_none());

            (next, follow)
        };

        self.state = next.0;
        self.follow_newest = next.1;
        self.note = None;
        self.apply();
    }

    fn press(&mut self, key: &str) {
        if key == "t" {
            self.categories = !self.categories;

            return;
        }

        if self.categories {
            return;
        }

        let action = match key {
            "j" | "down" => Some(TurnsKey::Down),
            "k" | "up" => Some(TurnsKey::Up),
            "g" => Some(TurnsKey::Top),
            "G" => Some(TurnsKey::Bottom),
            " " | "enter" => Some(TurnsKey::Toggle),
            "l" => Some(TurnsKey::Expand),
            "h" => Some(TurnsKey::Collapse),
            _ => None,
        };

        match (action, key) {
            (Some(found), _) => self.step(key, found),
            (None, "e" | "o") => {
                if let Some((turn, file)) = self.selected() {
                    self.note = Some(self.host.open_editor(&turn, file.as_ref()));
                }
            }
            (None, "d") => self.note = self.host.open_overlay(),
            (None, "f") => self.host.focus_diff_pane(),
            (None, "m") => self.host.toggle(Switch::Mode),
            (None, "c") => self.host.toggle(Switch::Context),
            (None, _) => {}
        }
    }

    fn click(&mut self, line: i64) {
        let Ok(line) = usize::try_from(line) else {
            return;
        };
        let Some(at) = self.top.saturating_add(line).checked_sub(HEADER_ROWS) else {
            return;
        };
        let picked = {
            let rows = self.rows();

            rows.get(at)
                .filter(|row| !matches!(row, Row::Detail { .. }))
                .and_then(key_of_row)
        };
        let Some(sel) = picked else { return };

        self.state.sel = Some(sel);

        let follow = {
            let rows = self.rows();

            target_of(&rows, self.state.sel.as_ref(), &self.entries)
                .is_none_or(|target| target.at.is_none())
        };

        self.follow_newest = follow;
        self.apply();
    }

    fn handle(&mut self, bytes: &[u8]) {
        for input in decode(&String::from_utf8_lossy(bytes)) {
            match input {
                Input::Key(key) => self.press(&key),
                Input::Click { row, .. } if !self.categories => self.click(row),
                Input::Click { .. }
                | Input::Wheel(_)
                | Input::Drag { .. }
                | Input::Release { .. } => {}
            }
        }
    }

    /// One poll: reload when the ring or the history changed (or a running turn's clock ticked), only while the tab is on screen.
    fn poll(&mut self) -> bool {
        if !self.host.focused() {
            return false;
        }

        let running = self.entries.iter().any(|entry| entry.running);
        let next = format!(
            "{}:{}",
            self.host.signature(),
            if running {
                self.host.now_ms() / 1000
            } else {
                0
            }
        );

        if next == self.signature {
            return false;
        }

        self.signature = next;
        self.load();

        true
    }

    /// Runs the pane until its input closes.
    pub(crate) fn run(&mut self, term: &mut dyn Terminal) {
        self.load();
        self.apply();
        self.draw(term);

        let mut last_poll = self.host.now_ms();

        while let Some(bytes) = term.read(Duration::from_millis(TICK_MS)) {
            if !bytes.is_empty() {
                self.handle(&bytes);
                self.draw(term);

                continue;
            }

            let (cols, rows) = term.size();
            let resized = (cols, rows) != self.last_size;

            if resized {
                self.wipe = true;
                self.last_frame.clear();
            }

            let now = self.host.now_ms();
            let due = now.saturating_sub(last_poll) >= POLL_MS;

            if due {
                last_poll = now;
            }

            if (due && self.poll()) || resized {
                self.draw(term);
            }
        }
    }

    /// The set of expanded turns, for a test to look at.
    #[must_use]
    pub const fn expanded(&self) -> &BTreeSet<u64> {
        &self.state.expanded
    }
}
