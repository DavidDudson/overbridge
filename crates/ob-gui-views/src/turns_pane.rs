//! A workspace's turns as a cursor-driven tree.
//!
//! The shell draws the lines, carries out the diff the pane asks for, and calls [`TurnsPane::refresh`] when a `changed` frame
//! names `turns/<ws>`; the pane reads nothing by itself.

use std::ops::Range;

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{Turn, Turns};

use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{Span, ViewLine, error_line, step};
use crate::slot::Slot;
use crate::turns::{OpenDiff, Row, Shut, open_diff, tree};

/// One file change of one turn, for the diff pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffTarget {
    pub ws: String,
    pub repo: String,
    /// Relative to the repo.
    pub path: String,
    /// Turn start, which names the change.
    pub turn_at: u64,
}

impl From<OpenDiff<'_>> for DiffTarget {
    fn from(diff: OpenDiff<'_>) -> Self {
        Self {
            ws: diff.ws.to_owned(),
            repo: diff.repo.to_owned(),
            path: diff.path.to_owned(),
            turn_at: diff.turn_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnsIntent {
    Diff(DiffTarget),
    Edit(DiffTarget),
    Turn {
        ws: String,
        turn_at: u64,
    },
    /// The selection moved: repoint a diff that is on screen, taking nothing else.
    Follow {
        ws: String,
        turn_at: u64,
        /// `(repo, path)` of the file to land on.
        file: Option<(String, String)>,
    },
    ToggleEverything,
    ToggleContext,
    Close,
}

const LATEST: usize = 3;
const PROMPT: usize = 44;

/// What [`TurnsPane::select_turn`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selected {
    Turn,
    /// Nothing is read yet; the first read selects it.
    Pending,
    /// The read holds no turn that started then.
    Gone,
}

/// A row by name: turn start, then the repo and path of a repo or file row.
type Held = (u64, Option<String>, Option<String>);

/// One line of the pane, formatted only when it is drawn.
#[derive(Debug)]
enum Item {
    Ready(ViewLine),
    Header,
    Row(usize),
    /// The turn's place in the read.
    Detail(usize),
    Latest,
}

/// A tree row kept as places in the read, so a frame rebuilds no tree.
#[derive(Debug)]
enum RowAt {
    Turn {
        turn: usize,
        prompt: String,
        took_ms: Option<u64>,
        added: u64,
        deleted: u64,
        open: bool,
    },
    Repo {
        turn: usize,
        /// The first file of the repo, which names it.
        file: usize,
        added: u64,
        deleted: u64,
    },
    File {
        turn: usize,
        file: usize,
    },
}

#[derive(Debug)]
pub struct TurnsPane {
    ws: String,
    slot: Slot<Turns>,
    shut: Shut,
    cursor: usize,
    /// Only the latest turns, which the user asks for.
    latest: bool,
    totals: bool,
    wanted: Option<TurnsIntent>,
    /// A turn asked for before the first read.
    sought: Option<u64>,
    /// The last window a read carried: a running turn has no reading to size it by.
    window: Option<u64>,
    /// The rows and lines, rebuilt when the read or what is shown changes.
    index: Vec<RowAt>,
    items: Vec<Item>,
}

impl TurnsPane {
    /// Empty until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new(ws: &str) -> Self {
        let mut pane = Self {
            ws: ws.to_owned(),
            slot: Slot::new(),
            shut: Shut::default(),
            cursor: 0,
            latest: false,
            totals: false,
            wanted: None,
            sought: None,
            window: None,
            index: Vec::new(),
            items: Vec::new(),
        };
        pane.rebuild();

        pane
    }

    #[must_use]
    pub fn view_key(&self) -> ViewKey {
        ViewKey::Turns(self.ws.clone())
    }

    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let key = self.view_key();
        let held = self.held();
        let changed = self.slot.refresh(fetch, &key);
        self.window = self
            .slot
            .model()
            .and_then(|model| model.context_window)
            .or(self.window);
        if changed {
            self.rebuild();
            self.cursor = held
                .and_then(|held| self.place_of(&held))
                .unwrap_or(self.cursor);
        }
        self.cursor = step(self.cursor, 0, self.index.len());
        if self.slot.model().is_some()
            && let Some(at) = self.sought.take()
        {
            self.select_turn(at);
        }

        changed
    }

    /// Puts the selection on the turn that started at `at`, showing every turn when it is older than the latest.
    pub fn select_turn(&mut self, at: u64) -> Selected {
        let Some(model) = self.slot.model() else {
            self.sought = Some(at);
            return Selected::Pending;
        };
        if !model.turns.iter().any(|turn| turn.at == at) {
            return Selected::Gone;
        }
        let held = (at, None, None);
        if self.place_of(&held).is_none() {
            self.latest = false;
            self.rebuild();
        }
        self.cursor = self.place_of(&held).unwrap_or(self.cursor);

        Selected::Turn
    }

    /// What the selection is on, unless it is the top row, which stays on the newest turn.
    fn held(&self) -> Option<Held> {
        (self.cursor > 0).then(|| self.identity(self.cursor))?
    }

    fn identity(&self, at: usize) -> Option<Held> {
        let turns = &self.slot.model()?.turns;
        Some(match self.index.get(at)? {
            RowAt::Turn { turn, .. } => (turns.get(*turn)?.at, None, None),
            RowAt::Repo { turn, file, .. } => {
                let turn = turns.get(*turn)?;
                (turn.at, Some(turn.files.get(*file)?.repo.clone()), None)
            }
            RowAt::File { turn, file } => {
                let turn = turns.get(*turn)?;
                let file = turn.files.get(*file)?;
                (turn.at, Some(file.repo.clone()), Some(file.path.clone()))
            }
        })
    }

    fn place_of(&self, held: &Held) -> Option<usize> {
        (0..self.index.len()).find(|&at| self.identity(at).as_ref() == Some(held))
    }

    pub const fn take_intent(&mut self) -> Option<TurnsIntent> {
        self.wanted.take()
    }

    fn count(&self) -> usize {
        self.slot.model().map_or(0, |model| model.turns.len())
    }

    fn row(&self, at: usize) -> Option<Row<'_>> {
        let turns = &self.slot.model()?.turns;
        Some(match self.index.get(at)? {
            RowAt::Turn {
                turn,
                prompt,
                took_ms,
                added,
                deleted,
                open,
            } => Row::Turn {
                turn: turns.get(*turn)?,
                prompt: prompt.clone(),
                took_ms: *took_ms,
                added: *added,
                deleted: *deleted,
                open: *open,
            },
            RowAt::Repo {
                turn,
                file,
                added,
                deleted,
            } => Row::Repo {
                repo: &turns.get(*turn)?.files.get(*file)?.repo,
                added: *added,
                deleted: *deleted,
            },
            RowAt::File { turn, file } => {
                let turn = turns.get(*turn)?;
                Row::File {
                    turn,
                    file: turn.files.get(*file)?,
                }
            }
        })
    }

    fn move_cursor(&mut self, delta: isize) {
        self.cursor = step(self.cursor, delta, self.index.len());
    }

    /// The row itself for a turn, the nearest turn above for a repo or file.
    fn turn_at(&self) -> Option<u64> {
        let turns = &self.slot.model()?.turns;
        self.index
            .get(..=self.cursor)?
            .iter()
            .rev()
            .find_map(|row| match row {
                RowAt::Turn { turn, .. } => turns.get(*turn).map(|turn| turn.at),
                RowAt::Repo { .. } | RowAt::File { .. } => None,
            })
    }

    fn set_open(&mut self, want_open: bool) {
        let Some(at) = self.turn_at() else {
            return;
        };
        if self.shut.is_open(&self.ws, at) != want_open {
            self.shut.toggle(&self.ws, at);
            self.rebuild();
        }
        if !want_open {
            let row = (0..self.index.len()).find(
                |&row| matches!(self.row(row), Some(Row::Turn { turn, .. }) if turn.at == at),
            );
            self.cursor = row.unwrap_or(self.cursor);
        }
    }

    fn toggle_open(&mut self) {
        if let Some(at) = self.turn_at() {
            self.set_open(!self.shut.is_open(&self.ws, at));
        }
    }

    fn target(&self) -> Option<DiffTarget> {
        let model = self.slot.model()?;
        match self.row(self.cursor)? {
            row @ Row::File { .. } => open_diff(model, &row).map(DiffTarget::from),
            Row::Turn { turn, .. } => turn.files.first().map(|file| DiffTarget {
                ws: model.ws.clone(),
                repo: file.repo.clone(),
                path: file.path.clone(),
                turn_at: turn.at,
            }),
            Row::Repo { .. } => None,
        }
    }

    fn ask(&mut self, intent: fn(DiffTarget) -> TurnsIntent) {
        if let Some(target) = self.target() {
            self.wanted = Some(intent(target));
        }
    }

    fn ask_diff(&mut self) {
        let intent = self
            .target()
            .map(TurnsIntent::Diff)
            .or_else(|| self.fileless_turn());
        if intent.is_some() {
            self.wanted = intent;
        }
    }

    fn follow(&self) -> Option<TurnsIntent> {
        if let Some(target) = self.target() {
            return Some(TurnsIntent::Follow {
                ws: target.ws,
                turn_at: target.turn_at,
                file: Some((target.repo, target.path)),
            });
        }
        let ws = self.slot.model()?.ws.clone();
        match self.row(self.cursor)? {
            Row::Turn { turn, .. } => Some(TurnsIntent::Follow {
                ws,
                turn_at: turn.at,
                file: None,
            }),
            Row::Repo { .. } | Row::File { .. } => None,
        }
    }

    fn fileless_turn(&self) -> Option<TurnsIntent> {
        let ws = self.slot.model()?.ws.clone();
        match self.row(self.cursor)? {
            Row::Turn { turn, .. } => Some(TurnsIntent::Turn {
                ws,
                turn_at: turn.at,
            }),
            Row::Repo { .. } | Row::File { .. } => None,
        }
    }

    #[must_use]
    pub fn summary(&self, open: bool) -> ViewLine {
        let mark = if open { "v " } else { "> " };
        let mut spans = vec![Span::new(mark, Token::InkMuted)];
        let current = self.slot.model().and_then(|model| model.turns.last());
        let count = self.count();
        let noun = if count == 1 { "turn" } else { "turns" };
        spans.push(Span::new(format!("{count} {noun}"), Token::InkBright));
        if let Some(turn) = current {
            let prompt = first_line(turn.prompt.as_deref());
            spans.push(Span::new(format!("  {}", fit(&prompt)), Token::Ink));
            let took = turn
                .ended_at
                .map(|end| format!("  {}", took_text(end.saturating_sub(turn.at))));
            spans.push(took.map_or_else(
                || Span::new("  running", Token::StatusRunning),
                |text| Span::new(text, Token::InkMuted),
            ));
        }

        ViewLine {
            spans,
            selected: false,
        }
    }

    /// Every line. A renderer that draws only what is on screen takes [`lines_in`](Self::lines_in).
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        self.lines_in(0..usize::MAX)
    }

    #[must_use]
    pub fn lines_in(&self, range: Range<usize>) -> Vec<ViewLine> {
        let cursor = self.cursor.min(self.index.len().saturating_sub(1));

        self.items
            .iter()
            .skip(range.start)
            .take(range.len())
            .filter_map(|item| self.line(item, cursor))
            .collect()
    }

    #[must_use]
    pub const fn line_count(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn selected_line(&self) -> Option<usize> {
        let cursor = self.cursor.min(self.index.len().saturating_sub(1));

        self.items
            .iter()
            .position(|item| matches!(item, Item::Row(index) if *index == cursor))
    }

    #[must_use]
    pub fn has_turns(&self) -> bool {
        self.count() > 0
    }

    pub fn click(&mut self, line: usize) {
        let hit = match self.items.get(line) {
            Some(Item::Row(index)) => Some(*index),
            Some(Item::Latest) => return self.toggle_latest(),
            Some(Item::Ready(_) | Item::Header | Item::Detail(_)) | None => None,
        };
        let Some(index) = hit else {
            return;
        };
        self.cursor = index;
        match self.row(index) {
            Some(Row::Turn { .. }) => {
                self.toggle_open();
                self.ask_diff();
            }
            Some(Row::File { .. }) => self.ask(TurnsIntent::Edit),
            Some(Row::Repo { .. }) | None => {}
        }
    }

    fn toggle_latest(&mut self) {
        self.latest = !self.latest;
        self.rebuild();
        self.move_cursor(0);
    }

    fn rebuild(&mut self) {
        let index = self.index_rows();
        let mut items: Vec<Item> = self
            .slot
            .error()
            .map(|error| Item::Ready(error_line(error)))
            .into_iter()
            .collect();
        if index.is_empty() {
            if self.slot.error().is_none() {
                items.push(Item::Ready(ViewLine::plain(
                    "No turns yet",
                    Token::InkMuted,
                )));
            }
        } else {
            items.push(Item::Header);
            items.extend(turn_items(&index));
            if self.count() > LATEST {
                items.push(Item::Latest);
            }
            if self.totals {
                items.extend(self.total_lines().into_iter().map(Item::Ready));
            }
        }
        self.index = index;
        self.items = items;
    }

    fn index_rows(&self) -> Vec<RowAt> {
        let Some(model) = self.slot.model() else {
            return Vec::new();
        };
        let limit = if self.latest { LATEST } else { usize::MAX };
        // The tree lists the newest turn first, so places count down from the end of the read.
        let mut newer = 0;
        let mut older = model.turns.len();
        let mut at = 0;
        let mut out = Vec::new();
        let rows = tree(model, &self.shut).into_iter().take_while(|row| {
            newer = usize::saturating_add(newer, usize::from(matches!(row, Row::Turn { .. })));
            newer <= limit
        });
        for row in rows {
            out.push(match row {
                Row::Turn {
                    prompt,
                    took_ms,
                    added,
                    deleted,
                    open,
                    ..
                } => {
                    older = older.saturating_sub(1);
                    at = older;
                    RowAt::Turn {
                        turn: at,
                        prompt,
                        took_ms,
                        added,
                        deleted,
                        open,
                    }
                }
                Row::Repo {
                    repo,
                    added,
                    deleted,
                } => RowAt::Repo {
                    turn: at,
                    file: model
                        .turns
                        .get(at)
                        .and_then(|turn| turn.files.iter().position(|file| file.repo == repo))
                        .unwrap_or_default(),
                    added,
                    deleted,
                },
                Row::File { turn, file } => RowAt::File {
                    turn: at,
                    file: turn
                        .files
                        .iter()
                        .position(|other| std::ptr::eq(other, file))
                        .unwrap_or_default(),
                },
            });
        }

        out
    }

    fn line(&self, item: &Item, cursor: usize) -> Option<ViewLine> {
        Some(match item {
            Item::Ready(line) => line.clone(),
            Item::Header => ViewLine::plain(
                format!(
                    "  {:<PROMPT$}{:>8}{:>8}{:>6}     Diff",
                    "Prompt", "Time", "Context", "Tools"
                ),
                Token::InkMuted,
            ),
            Item::Row(index) => {
                let mut line = row_line(&self.row(*index)?, self.window);
                line.selected = *index == cursor;
                line
            }
            Item::Detail(turn) => detail_line(self.slot.model()?.turns.get(*turn)?, self.window),
            Item::Latest => {
                let words = if self.latest {
                    format!("Show all {}", self.count())
                } else {
                    format!("Show latest {LATEST}")
                };
                ViewLine::plain(words, Token::InkMuted)
            }
        })
    }

    fn total_lines(&self) -> Vec<ViewLine> {
        let mut out = vec![ViewLine::plain("Totals by category", Token::InkBright)];
        let categories = self.slot.model().map_or(&[][..], |model| &model.categories);
        out.extend(categories.iter().map(|total| {
            ViewLine::plain(
                format!(
                    "  {:<14}{:>4} turns{:>9}{:>8} tokens",
                    total.category.as_str(),
                    total.turns,
                    took_text(total.ms),
                    compact(total.tokens),
                ),
                Token::Ink,
            )
        }));

        out
    }
}
/// Each row, with an open turn's detail line after its files.
fn turn_items(index: &[RowAt]) -> Vec<Item> {
    let mut items = Vec::with_capacity(index.len());
    let mut shown = None;
    for (row, at) in index.iter().enumerate() {
        if let RowAt::Turn { turn, open, .. } = at {
            items.extend(shown.take().map(Item::Detail));
            shown = open.then_some(*turn);
        }
        items.push(Item::Row(row));
    }
    items.extend(shown.map(Item::Detail));

    items
}

fn counts(added: u64, deleted: u64) -> [Span; 2] {
    [
        Span::new(format!(" +{added}"), Token::StatusDone),
        Span::new(format!(" -{deleted}"), Token::StatusFailed),
    ]
}

/// `850ms`, `3.5s` or `2m05s`.
fn took_text(ms: u64) -> String {
    if ms < 1000 {
        return format!("{ms}ms");
    }
    if ms < 60_000 {
        return format!("{}.{}s", ms / 1000, ms % 1000 / 100);
    }
    let secs = ms / 1000;

    format!("{}m{:02}s", secs / 60, secs % 60)
}

fn fit(text: &str) -> String {
    let mut out: String = text
        .chars()
        .filter(|ch| !ch.is_control())
        .take(PROMPT)
        .collect();
    if text.chars().nth(PROMPT).is_some() {
        out.pop();
        out.push('…');
    }

    out
}

fn first_line(prompt: Option<&str>) -> String {
    prompt
        .and_then(|text| text.lines().next())
        .filter(|line| !line.is_empty())
        .unwrap_or("(no prompt)")
        .to_owned()
}

fn compact(count: u64) -> String {
    if count < 1000 {
        return count.to_string();
    }
    if count < 1_000_000 {
        return format!("{}k", count / 1000);
    }

    format!("{}.{}M", count / 1_000_000, count % 1_000_000 / 100_000)
}

/// `3.2%` under ten percent of the window, else `12%`.
fn share(count: u64, window: u64) -> String {
    let tenths = count
        .saturating_mul(1000)
        .saturating_add(window / 2)
        .checked_div(window)
        .unwrap_or(0);
    if tenths < 100 {
        return format!("{}.{}%", tenths / 10, tenths % 10);
    }

    format!("{}%", tenths.saturating_add(5) / 10)
}

fn context_text(added: Option<i64>, window: Option<u64>) -> String {
    added.map_or_else(
        || "-".to_owned(),
        |count| {
            let sign = if count < 0 { "-" } else { "+" };
            let size = count.unsigned_abs();
            let amount = window.map_or_else(|| compact(size), |window| share(size, window));

            format!("{sign}{amount}")
        },
    )
}

fn checks_span(turn: &Turn) -> Span {
    match turn.checks {
        None => Span::new("  - ", Token::InkMuted),
        Some(checks) if checks.failed > 0 => Span::new("  ✗ ", Token::StatusFailed),
        Some(_) => Span::new("  ✓ ", Token::StatusDone),
    }
}

fn detail_line(turn: &Turn, window: Option<u64>) -> ViewLine {
    let mut words = Vec::new();
    if turn.files.is_empty() {
        words.push("No files changed.".to_owned());
    }
    if let Some(after) = turn.context_after {
        words.push(window.map_or_else(
            || format!("Context was {} after this turn.", compact(after)),
            |window| format!("Context in use after this turn: {}.", share(after, window)),
        ));
    }
    words.push(turn.checks.map_or_else(
        || "No checks.".to_owned(),
        |checks| format!("Checks: {} run, {} failed.", checks.run, checks.failed),
    ));

    ViewLine::plain(format!("    {}", words.join(" ")), Token::InkMuted)
}

fn row_line(row: &Row<'_>, window: Option<u64>) -> ViewLine {
    let mut spans = Vec::new();
    match row {
        Row::Turn {
            turn,
            prompt,
            took_ms,
            added,
            deleted,
            open,
        } => {
            spans.push(Span::new(if *open { "v " } else { "> " }, Token::InkMuted));
            spans.push(Span::new(format!("{:<PROMPT$}", fit(prompt)), Token::Ink));
            match took_ms {
                Some(ms) => {
                    spans.push(Span::new(format!("{:>8}", took_text(*ms)), Token::InkMuted));
                }
                None => spans.push(Span::new(format!("{:>8}", "running"), Token::StatusRunning)),
            }
            let calls: u64 = turn.tools.iter().map(|tool| tool.calls).sum();
            spans.push(Span::new(
                format!("{:>8}{calls:>6}", context_text(turn.context_added, window)),
                Token::InkMuted,
            ));
            spans.push(checks_span(turn));
            spans.extend(counts(*added, *deleted));
        }
        Row::Repo {
            repo,
            added,
            deleted,
        } => {
            spans.push(Span::new(format!("    {repo}"), Token::InkBright));
            spans.extend(counts(*added, *deleted));
        }
        Row::File { file, .. } => {
            spans.push(Span::new(format!("        {}", file.path), Token::Ink));
            spans.extend(counts(file.added, file.deleted));
        }
    }

    ViewLine {
        spans,
        selected: false,
    }
}

impl Pane<Vec<ViewLine>> for TurnsPane {
    fn title(&self) -> String {
        format!("Turns {}", self.ws)
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let before = self.cursor;
        match key_name(key).as_str() {
            "down" | "j" => self.move_cursor(1),
            "up" | "k" => self.move_cursor(-1),
            "g" => self.move_cursor(isize::MIN),
            "G" => self.move_cursor(isize::MAX),
            "right" | "l" => self.set_open(true),
            "left" | "h" => self.set_open(false),
            " " => self.toggle_open(),
            "enter" | "d" => self.ask_diff(),
            "e" => self.ask(TurnsIntent::Edit),
            "a" => self.toggle_latest(),
            "t" => {
                self.totals = !self.totals;
                self.rebuild();
            }
            "m" => self.wanted = Some(TurnsIntent::ToggleEverything),
            "c" => self.wanted = Some(TurnsIntent::ToggleContext),
            "escape" => self.wanted = Some(TurnsIntent::Close),
            _other => return KeyOutcome::Ignored,
        }
        if self.cursor != before {
            self.wanted = self.follow().or_else(|| self.wanted.take());
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use crate::fetch::FetchError;

    use super::*;

    const BODY: &str = r#"{"ws":"ws1","turns":[
        {"at":1000,"endedAt":4500,"prompt":"first\nsecond","files":[
            {"repo":"b","path":"x.rs","added":3,"deleted":1},
            {"repo":"a","path":"y.rs","added":2,"deleted":0}]},
        {"at":9000,"prompt":"now","files":[]}]}"#;

    struct Served(Result<String, FetchError>);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            self.0.clone()
        }
    }

    fn press(pane: &mut TurnsPane, names: &[&str]) {
        for name in names {
            let key = Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            };
            assert_eq!(pane.key(&key), KeyOutcome::Consumed, "key {name}");
        }
    }

    fn texts(pane: &mut TurnsPane) -> Vec<String> {
        pane.view().iter().map(ViewLine::text).collect()
    }

    fn loaded() -> TurnsPane {
        let mut pane = TurnsPane::new("ws1");
        assert!(pane.refresh(&Served(Ok(BODY.to_owned()))));
        pane
    }

    fn selected(pane: &mut TurnsPane) -> Vec<String> {
        pane.view()
            .iter()
            .filter(|line| line.selected)
            .map(ViewLine::text)
            .collect()
    }

    const NOW: &str =
        "v now                                          running       -     0  -  +0 -0";
    const FIRST: &str =
        "v first                                           3.5s       -     0  -  +5 -1";
    const FIRST_SHUT: &str =
        "> first                                           3.5s       -     0  -  +5 -1";
    const NO_FILES: &str = "    No files changed. No checks.";
    const HEADER: &str =
        "  Prompt                                          Time Context Tools     Diff";

    fn target(repo: &str, path: &str) -> DiffTarget {
        DiffTarget {
            ws: "ws1".to_owned(),
            repo: repo.to_owned(),
            path: path.to_owned(),
            turn_at: 1000,
        }
    }

    #[test]
    fn the_summary_counts_turns_and_names_the_current_one() {
        assert_eq!(loaded().summary(false).text(), "> 2 turns  now  running");
    }

    #[test]
    fn every_turn_lists_its_files_by_repo_and_a_file_asks_for_its_diff_or_editor() {
        let mut pane = loaded();
        assert_eq!(texts(&mut pane)[..4], [HEADER, NOW, NO_FILES, FIRST]);

        press(&mut pane, &["down", "down", "down"]);
        assert_eq!(
            texts(&mut pane)[4..],
            [
                "    a +2 -0",
                "        y.rs +2 -0",
                "    b +3 -1",
                "        x.rs +3 -1",
                "    No checks.",
            ]
        );
        assert_eq!(pane.take_intent(), Some(follow(1000, Some(("a", "y.rs")))));

        press(&mut pane, &["enter"]);
        assert_eq!(
            pane.take_intent(),
            Some(TurnsIntent::Diff(target("a", "y.rs")))
        );
        press(&mut pane, &["e"]);
        assert_eq!(
            pane.take_intent(),
            Some(TurnsIntent::Edit(target("a", "y.rs")))
        );
    }

    #[rstest]
    #[case::enter("enter")]
    #[case::d("d")]
    fn a_turn_with_no_recorded_files_still_asks_for_its_diff(#[case] key: &str) {
        let mut pane = loaded();
        press(&mut pane, &[key]);

        assert_eq!(
            pane.take_intent(),
            Some(TurnsIntent::Turn {
                ws: "ws1".to_owned(),
                turn_at: 9000,
            })
        );
    }

    #[test]
    fn a_click_on_a_turn_with_no_recorded_files_asks_for_its_diff() {
        let mut pane = loaded();
        pane.click(1);

        assert!(matches!(
            pane.take_intent(),
            Some(TurnsIntent::Turn { turn_at: 9000, .. })
        ));
    }

    #[test]
    fn a_turn_with_no_recorded_files_has_nothing_to_edit() {
        let mut pane = loaded();
        press(&mut pane, &["e"]);

        assert_eq!(pane.take_intent(), None);
    }

    #[rstest]
    #[case::everything("m", TurnsIntent::ToggleEverything)]
    #[case::context("c", TurnsIntent::ToggleContext)]
    #[case::close("escape", TurnsIntent::Close)]
    fn a_view_key_asks_the_shell(#[case] key: &str, #[case] want: TurnsIntent) {
        let mut pane = loaded();
        press(&mut pane, &[key]);

        assert_eq!(pane.take_intent(), Some(want));
    }

    #[test]
    fn every_turn_shows_until_only_the_latest_three_are_asked_for() {
        let body = r#"{"ws":"ws1","turns":[
            {"at":1,"endedAt":2,"prompt":"one","files":[]},
            {"at":3,"endedAt":4,"prompt":"two","files":[]},
            {"at":5,"endedAt":6,"prompt":"three","files":[]},
            {"at":7,"endedAt":8,"prompt":"four","files":[]}]}"#;
        let mut pane = TurnsPane::new("ws1");
        pane.refresh(&Served(Ok(body.to_owned())));

        assert_eq!(texts(&mut pane).len(), 10);
        assert_eq!(texts(&mut pane)[9], "Show latest 3");

        press(&mut pane, &["down", "down", "down", "a"]);
        assert_eq!(texts(&mut pane).len(), 8);
        assert_eq!(texts(&mut pane)[7], "Show all 4");
        assert!(selected(&mut pane)[0].starts_with("v two "));
    }

    #[rstest]
    #[case::small(6_400, 80_000, "+3.2%", "40%")]
    #[case::large(-24_000, 84_000, "-12%", "42%")]
    fn a_known_window_shows_context_as_a_share_of_it(
        #[case] added: i64,
        #[case] after: u64,
        #[case] row: &str,
        #[case] in_use: &str,
    ) {
        let body = format!(
            r#"{{"ws":"ws1","contextWindow":200000,"turns":[{{"at":0,"endedAt":1000,"prompt":"p",
            "files":[],"contextAdded":{added},"contextAfter":{after}}}]}}"#
        );
        let mut pane = TurnsPane::new("ws1");
        pane.refresh(&Served(Ok(body)));

        let lines = texts(&mut pane);

        assert_eq!(
            (
                lines[1].split_whitespace().nth(3),
                lines[2].contains(&format!("in use after this turn: {in_use}."))
            ),
            (Some(row), true)
        );
    }

    #[rstest]
    #[case::older_turn(&["j"], ("b", "x.rs"))]
    #[case::file(&["j", "j", "j"], ("a", "y.rs"))]
    fn moving_the_selection_follows_it(#[case] keys: &[&str], #[case] file: (&str, &str)) {
        let mut pane = loaded();

        press(&mut pane, keys);

        assert_eq!(pane.take_intent(), Some(follow(1000, Some(file))));
    }

    #[test]
    fn moving_to_a_turn_with_no_recorded_files_follows_the_turn() {
        let mut pane = loaded();

        press(&mut pane, &["j", "k"]);

        assert_eq!(pane.take_intent(), Some(follow(9000, None)));
    }

    fn follow(turn_at: u64, file: Option<(&str, &str)>) -> TurnsIntent {
        TurnsIntent::Follow {
            ws: "ws1".to_owned(),
            turn_at,
            file: file.map(|(repo, path)| (repo.to_owned(), path.to_owned())),
        }
    }

    #[test]
    fn a_move_that_stays_put_follows_nothing() {
        let mut pane = loaded();

        press(&mut pane, &["k"]);

        assert_eq!(pane.take_intent(), None);
    }

    #[test]
    fn a_turn_row_shows_context_tool_calls_and_failed_checks_and_t_lists_totals() {
        let body = r#"{"ws":"ws1","turns":[{"at":0,"endedAt":1000,"prompt":"p","files":[],
            "tools":[{"tool":"Bash","calls":2},{"tool":"Read","calls":3}],
            "checks":{"run":2,"failed":1},"contextAdded":-4200,"contextAfter":84000}],
            "categories":[{"category":"implementing","turns":4,"ms":725000,"tokens":1200000,"output":1}]}"#;
        let mut pane = TurnsPane::new("ws1");
        pane.refresh(&Served(Ok(body.to_owned())));

        press(&mut pane, &["t"]);

        assert_eq!(
            texts(&mut pane)[1..],
            [
                "v p                                               1.0s     -4k     5  ✗  +0 -0",
                "    No files changed. Context was 84k after this turn. Checks: 2 run, 1 failed.",
                "Totals by category",
                "  implementing     4 turns   12m05s    1.2M tokens",
            ]
        );
    }

    #[test]
    fn a_click_shuts_and_opens_a_turn_and_asks_to_edit_a_clicked_file() {
        let mut pane = loaded();
        let open = texts(&mut pane).len();
        pane.click(3);
        assert!(matches!(pane.take_intent(), Some(TurnsIntent::Diff(_))));
        assert!(texts(&mut pane).len() < open, "{:?}", texts(&mut pane));
        pane.click(3);
        assert_eq!(texts(&mut pane).len(), open);
        pane.take_intent();
        pane.click(5);
        assert!(matches!(pane.take_intent(), Some(TurnsIntent::Edit(_))));
        pane.click(0);
        assert_eq!(pane.take_intent(), None);
    }

    #[test]
    fn a_turn_is_selected_by_its_start_once_it_is_read() {
        let mut early = TurnsPane::new("ws1");
        let first = early.select_turn(1000);
        early.refresh(&Served(Ok(BODY.to_owned())));

        let gone = early.select_turn(1);

        assert_eq!((first, gone), (Selected::Pending, Selected::Gone));
        assert!(selected(&mut early)[0].starts_with("v first"));
    }

    #[test]
    fn left_on_a_file_closes_its_turn_and_puts_the_cursor_on_it() {
        let mut pane = loaded();
        press(&mut pane, &["down", "down", "down", "left"]);

        assert_eq!(selected(&mut pane), [FIRST_SHUT]);
        assert_eq!(pane.view().len(), 4);
    }

    #[rstest]
    #[case::up_at_the_top(&["up", "up"], NOW)]
    #[case::last(&["G"], "        x.rs +3 -1")]
    #[case::first(&["G", "g"], NOW)]
    #[case::down_past_the_end(&["right", "down", "down", "down", "down", "j"], "        x.rs +3 -1")]
    fn the_cursor_stays_on_a_row(#[case] keys: &[&str], #[case] want: &str) {
        let mut pane = loaded();
        press(&mut pane, keys);

        assert_eq!(selected(&mut pane), [want]);
    }

    #[test]
    fn a_failed_read_keeps_the_last_turns_under_an_error_line() {
        let mut pane = loaded();
        let down = Served(Err(FetchError::Unavailable("socket closed".to_owned())));

        assert!(pane.refresh(&down));

        assert_eq!(
            texts(&mut pane),
            [
                "! Server unavailable: socket closed. Check that the server is running",
                HEADER,
                NOW,
                NO_FILES,
                FIRST,
                "    a +2 -0",
                "        y.rs +2 -0",
                "    b +3 -1",
                "        x.rs +3 -1",
                "    No checks.",
            ]
        );
    }

    #[test]
    fn a_read_that_adds_rows_above_keeps_the_selected_file() {
        let mut pane = loaded();
        press(&mut pane, &["down", "down", "down"]);
        let body = BODY.replace(
            r#""prompt":"now","files":[]"#,
            r#""prompt":"now","files":[{"repo":"a","path":"new.rs","added":1,"deleted":0}]"#,
        );

        pane.refresh(&Served(Ok(body)));

        assert_eq!(selected(&mut pane), ["        y.rs +2 -0"]);
    }

    #[test]
    fn a_range_of_lines_is_that_slice_and_the_selection_names_its_line() {
        let mut pane = loaded();
        press(&mut pane, &["down"]);
        let lines = pane.lines();

        assert_eq!(pane.line_count(), 9);
        assert_eq!(pane.lines_in(3..5), lines[3..5]);
        assert_eq!(pane.selected_line(), Some(3));
    }

    #[test]
    fn an_empty_pane_says_so_and_the_shell_keys_pass_through() {
        let mut pane = TurnsPane::new("ws1");
        assert_eq!(texts(&mut pane), ["No turns yet"]);
        assert_eq!(pane.summary(true).text(), "v 0 turns");

        let quit = Key {
            name: "q".to_owned(),
            modifiers: Modifiers::CTRL,
        };
        assert_eq!(pane.key(&quit), KeyOutcome::Ignored);
        assert_eq!(pane.title(), "Turns ws1");
        assert_eq!(pane.view_key(), ViewKey::Turns("ws1".to_owned()));
    }

    #[rstest]
    #[case(850, "850ms")]
    #[case(3500, "3.5s")]
    #[case(125_000, "2m05s")]
    fn a_run_time_reads_in_the_nearest_unit(#[case] ms: u64, #[case] want: &str) {
        assert_eq!(took_text(ms), want);
    }
}
