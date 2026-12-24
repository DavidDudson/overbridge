//! The diff pane on the shell's `Pane` trait. State and logic stay in `ob-gui-diff`; this file maps a window of
//! rows to GPUI elements, and nothing else in the crate names the toolkit.

use gpui::{
    AnyElement, Div, FontFeatures, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    div, px, rgb,
};
use ob_action::{Scope, TurnSpan};
use ob_diff::FileDiff;
use ob_diffview::{Mode, SpanCache};
use ob_gui_api::metrics::space;
use ob_gui_api::{Key, KeyOutcome, Pane, Size, Theme, Token};
use ob_gui_diff::{DiffState, FileFocus, Findings, Mark, PatchAction};

use crate::keys::{Command, Effect, apply, command, next_scope};
use crate::rows::{Cell, Flag, RowView, Tone, row_view};
use crate::syntax::Syntax;

/// Spaces a tab is drawn as.
const TAB_COLUMNS: usize = 4;

/// Tunables of the pane. Every field has a default.
#[derive(Debug, Clone)]
pub struct DiffConfig {
    /// Monospace font family.
    pub font_family: SharedString,
    /// Font size in pixels.
    pub font_size: f32,
    /// Whether contextual ligatures are drawn.
    pub ligatures: bool,
    /// Height of a row in pixels.
    pub row_height: u16,
    /// Width of a line-number column in pixels.
    pub number_width: f32,
    /// Width of the change bar at the left of a row in pixels.
    pub bar_width: f32,
    /// Width of the minimap strip in pixels.
    pub minimap_width: f32,
    /// Word-diff pairs kept between frames.
    pub span_cache: usize,
    /// Largest side of a hunk, in bytes, that is syntax highlighted; zero turns highlighting off.
    pub syntax_max_bytes: usize,
    /// Milliseconds between reloads of the diff while follow mode is on.
    pub follow_interval_ms: u64,
}

impl Default for DiffConfig {
    fn default() -> Self {
        Self {
            font_family: SharedString::from("monospace"),
            font_size: 13.0,
            ligatures: true,
            row_height: 20,
            number_width: 44.0,
            bar_width: 3.0,
            minimap_width: 6.0,
            span_cache: 4096,
            syntax_max_bytes: 262_144,
            follow_interval_ms: 2000,
        }
    }
}

/// How many whole rows fit in `pixels`; at least one.
fn rows_that_fit(pixels: u32, row_height: u16) -> usize {
    let rows = pixels.checked_div(u32::from(row_height)).unwrap_or(pixels);
    usize::try_from(rows).unwrap_or(usize::MAX).max(1)
}

/// The index in `new` of the first file that is not, as it is, in `old`.
fn first_changed(old: &[FileDiff], new: &[FileDiff]) -> Option<usize> {
    new.iter().position(|file| !old.contains(file))
}

/// The fill of a cell and of its changed words. A removed line has none: it is told apart by its muted text and its sign.
const fn grounds(tone: Tone) -> (Token, Token) {
    match tone {
        Tone::Context | Tone::Removed => (Token::Deck, Token::Deck),
        Tone::Added => (Token::DiffAdded, Token::DiffChanged),
    }
}

/// The text colour of a segment: syntax colours on an unchanged line only; `None` inherits the pane's.
const fn text_token(tone: Tone, syntax: Option<Token>) -> Option<Token> {
    match tone {
        Tone::Context => syntax,
        Tone::Added => Some(Token::InkBright),
        Tone::Removed => Some(Token::InkMuted),
    }
}

/// The colour of a line's number and sign.
const fn gutter_token(tone: Tone) -> Token {
    match tone {
        Tone::Added => Token::InkBright,
        Tone::Context | Tone::Removed => Token::InkMuted,
    }
}

/// The fill behind a line number. A marked row (cursor or selection) keeps its own, so it stays visible.
const fn number_ground(tone: Tone, marked: bool) -> Option<Token> {
    match tone {
        Tone::Added if !marked => Some(Token::DiffAdded),
        Tone::Added | Tone::Context | Tone::Removed => None,
    }
}

/// Inside a selection the cursor's row carries a bright bar, so the moving end stays visible.
fn cursor_bar(index: usize, cursor: usize, selection: Option<(usize, usize)>) -> Option<Token> {
    selection
        .filter(|_| index == cursor)
        .map(|_| Token::InkBright)
}

const fn sign(tone: Tone) -> &'static str {
    match tone {
        Tone::Context => "\u{a0}\u{a0}",
        Tone::Added => "+\u{a0}",
        Tone::Removed => "\u{2212}\u{a0}",
    }
}

/// Text as drawn: tabs become spaces and spaces do not collapse.
fn display(text: &str) -> String {
    text.replace('\t', &" ".repeat(TAB_COLUMNS))
        .replace(' ', "\u{a0}")
}

/// The diff pane: a window of rows over a [`DiffState`], a change bar per row and a minimap strip.
#[derive(Debug)]
pub struct DiffPane {
    state: DiffState,
    theme: Theme,
    config: DiffConfig,
    cache: SpanCache,
    syntax: Syntax,
    rows: usize,
    effects: Vec<Effect>,
    follow: bool,
    scope: Scope,
    /// Why the last stage, unstage or revert key did nothing.
    refused: Option<&'static str>,
    /// Changed lines the focused view leaves out, as the server counted them.
    hidden_lines: u64,
    turn: Option<TurnSpan>,
    note: Option<String>,
}

impl DiffPane {
    /// A pane over `files`, split view, sized to one row until the shell resizes it.
    #[must_use]
    pub fn new(files: Vec<FileDiff>, theme: Theme, config: DiffConfig) -> Self {
        let cache = SpanCache::new(config.span_cache);
        let syntax = Syntax::new(config.syntax_max_bytes);
        Self {
            state: DiffState::new(files, Mode::Split),
            theme,
            config,
            cache,
            syntax,
            rows: 1,
            effects: Vec::new(),
            follow: false,
            scope: Scope::Branch,
            refused: None,
            hidden_lines: 0,
            turn: None,
            note: None,
        }
    }

    /// Draws with `theme` from the next frame; the diff, cursor, folds and follow mode stay.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Shows a new diff as the last one was laid out, from the top.
    pub fn set_files(&mut self, files: Vec<FileDiff>, focus: Vec<Option<FileFocus>>) {
        self.syntax.clear();
        self.state = self.state.replaced(files, focus);
    }

    /// Takes the count of changed lines the focused view leaves out. True when it changed.
    pub const fn count_hidden(&mut self, lines: u64) -> bool {
        std::mem::replace(&mut self.hidden_lines, lines) != lines
    }

    /// The files and changed lines the focused view leaves out.
    #[must_use]
    pub fn hidden(&self) -> (usize, u64) {
        let files = self
            .state
            .focus()
            .iter()
            .flatten()
            .filter(|focus| focus.note.hidden)
            .count();
        (files, self.hidden_lines)
    }

    /// Switches between the focused view and everything.
    pub fn toggle_everything(&mut self) {
        self.state.toggle_everything(self.rows);
    }

    /// Switches the focused view between context and relaxed context.
    pub fn toggle_relaxed(&mut self) {
        self.state.toggle_relaxed(self.rows);
    }

    /// The lines of context the focused view keeps in the file under the cursor.
    #[must_use]
    pub fn context_lines(&self) -> Option<u32> {
        let focus = self.state.focus();
        let file = self.state.current_file().unwrap_or(0);
        let found = focus
            .get(file)
            .and_then(Option::as_ref)
            .or_else(|| focus.iter().flatten().next())?;
        Some(if self.state.relaxed() {
            found.relaxed_context
        } else {
            found.context
        })
    }

    /// Shows the held review findings of the diff, which stay over later reloads. True when they differ from those shown.
    pub fn set_findings(&mut self, findings: Findings) -> bool {
        self.state.set_findings(findings, self.rows)
    }

    /// What the diff shown compares.
    #[must_use]
    pub const fn scope(&self) -> Scope {
        self.scope
    }

    /// The turn shown, in the turn scope.
    #[must_use]
    pub const fn turn(&self) -> Option<&TurnSpan> {
        self.turn.as_ref()
    }

    /// The turn a reload asks for: none in another scope, and none for the newest turn, which a reload follows.
    #[must_use]
    pub fn pinned(&self) -> Option<u64> {
        self.turn
            .as_ref()
            .filter(|turn| !turn.latest)
            .map(|turn| turn.at)
    }

    /// Why the diff shown is empty, when the server says.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Takes what a read said about its diff beside the files. True when that changed.
    pub fn describe(&mut self, turn: Option<TurnSpan>, note: Option<String>) -> bool {
        let changed = (&self.turn, &self.note) != (&turn, &note);
        self.turn = turn;
        self.note = note;
        changed
    }

    /// Puts the cursor on file number `file` of the diff, showing everything when the focused view hides it.
    pub fn goto_file(&mut self, file: usize) {
        if !self.state.goto_file(file, self.rows)
            && !self.state.everything()
            && file < self.state.files().len()
        {
            self.state.toggle_everything(self.rows);
            self.state.goto_file(file, self.rows);
        }
    }

    /// Why the last patch key did nothing.
    #[must_use]
    pub const fn refused(&self) -> Option<&'static str> {
        self.refused
    }

    /// Shows the diff read for `scope`. The cursor stays on its file when the new diff has it.
    pub fn show(&mut self, scope: Scope, files: Vec<FileDiff>, focus: Vec<Option<FileFocus>>) {
        self.scope = scope;
        self.refused = None;
        self.refresh_in_place(files, focus);
    }

    /// Whether follow mode is on.
    #[must_use]
    pub const fn following(&self) -> bool {
        self.follow
    }

    /// How long the shell waits between reloads while following.
    #[must_use]
    pub const fn follow_interval(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.config.follow_interval_ms)
    }

    /// Shows a new diff after a change to the files. The cursor stays on the file it was on when that file is
    /// still in the diff; in follow mode it moves to the first file that changed, when one did.
    /// True when the diff differs from the one shown.
    pub fn refresh(&mut self, files: Vec<FileDiff>, focus: Vec<Option<FileFocus>>) -> bool {
        self.refresh_with(files, focus, self.follow)
    }

    /// Like [`Self::refresh`] but the cursor never follows a change: for a reload the user's own action caused.
    pub fn refresh_in_place(
        &mut self,
        files: Vec<FileDiff>,
        focus: Vec<Option<FileFocus>>,
    ) -> bool {
        self.refresh_with(files, focus, false)
    }

    fn refresh_with(
        &mut self,
        files: Vec<FileDiff>,
        focus: Vec<Option<FileFocus>>,
        follow: bool,
    ) -> bool {
        if files.as_slice() == self.state.files() {
            let before = self.state.focus() != focus.as_slice();
            self.state.set_focus(focus, self.rows);
            return before;
        }
        let changed = first_changed(self.state.files(), &files).filter(|_| follow);
        let path = self
            .state
            .current_file()
            .and_then(|index| self.state.files().get(index))
            .map(|file| file.path.clone());
        let current = self.state.current_file();
        let kept = path.and_then(|path| {
            let stays = current.filter(|at| files.get(*at).is_some_and(|file| file.path == path));
            stays.or_else(|| files.iter().position(|file| file.path == path))
        });
        self.set_files(files, focus);
        let moved = changed.is_some_and(|index| self.state.goto_file(index, self.rows));
        if let Some(index) = kept.filter(|_| !moved) {
            self.state.goto_file(index, self.rows);
        }
        true
    }

    /// Scrolls the window by `rows` (negative is up), as a wheel does.
    pub fn scroll(&mut self, rows: i32) {
        let by = usize::try_from(rows.unsigned_abs()).unwrap_or(usize::MAX);
        let step = if rows < 0 {
            ob_gui_diff::Move::Up(by)
        } else {
            ob_gui_diff::Move::Down(by)
        };
        self.state.scroll(step, self.rows);
    }

    /// What the keys since the last call asked the shell to do (copy, stage, unstage, revert, open in editor), oldest first.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The state, for the shell to read the cursor's file or hunk.
    #[must_use]
    pub const fn state(&self) -> &DiffState {
        &self.state
    }

    fn colour(&self, token: Token) -> gpui::Rgba {
        rgb(self.theme.color(token).hex())
    }

    fn number(&self, number: usize, tone: Tone, marked: bool, finding: Option<Flag>) -> Div {
        let column = div()
            .flex()
            .flex_row()
            .justify_end()
            .w(px(self.config.number_width))
            .pr(px(f32::from(space::S8)))
            .flex_none()
            .text_color(self.colour(gutter_token(tone)))
            .gap(px(f32::from(space::S4)))
            .children(finding.map(|flag| {
                div()
                    .text_color(self.colour(flag.token()))
                    .child(flag.glyph())
            }))
            .child(number.to_string());
        match number_ground(tone, marked) {
            Some(token) => column.bg(self.colour(token)),
            None => column,
        }
    }

    fn text(&self, cell: &Cell) -> Div {
        let (ground, word) = grounds(cell.tone);
        let segments: Vec<Div> = cell
            .segments
            .iter()
            .map(|segment| {
                let piece = div().child(display(&segment.text));
                let piece = match text_token(cell.tone, segment.token) {
                    Some(token) => piece.text_color(self.colour(token)),
                    None => piece,
                };
                if segment.changed {
                    piece.bg(self.colour(word))
                } else {
                    piece
                }
            })
            .collect();
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(self.colour(ground))
            .child(
                div()
                    .text_color(self.colour(gutter_token(cell.tone)))
                    .child(sign(cell.tone)),
            )
            .children(segments)
    }

    fn half(&self, cell: Option<&Cell>, marked: bool) -> Div {
        let side = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden();
        match cell {
            Some(cell) => side
                .child(self.number(cell.number, cell.tone, marked, cell.finding))
                .child(self.text(cell)),
            None => side.bg(self.colour(Token::Deck)),
        }
    }

    fn body(&self, view: &RowView, marked: bool) -> Div {
        let wide = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden();
        match view {
            RowView::File {
                folder,
                name,
                tag,
                added,
                removed,
                kept,
                off,
            } => {
                let part =
                    |token, text: &str| div().text_color(self.colour(token)).child(display(text));
                wide.gap(px(f32::from(space::S8)))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .child(part(Token::InkMuted, folder))
                            .child(part(Token::InkBright, name)),
                    )
                    .children(tag.as_deref().map(|tag| part(Token::InkMuted, tag)))
                    .child(part(Token::StatusDone, &format!("+{added}")))
                    .child(part(Token::StatusFailed, &format!("\u{2212}{removed}")))
                    .children(
                        (*kept > 0)
                            .then(|| part(Token::StatusAttention, &format!("\u{25c6}{kept}"))),
                    )
                    .children((*off > 0).then(|| part(Token::InkMuted, &format!("\u{25c7}{off}"))))
            }
            RowView::Outside => wide
                .pl(px(f32::from(space::S8)))
                .text_color(self.colour(Token::InkBright))
                .child(display("Findings outside this diff")),
            RowView::Note { flag, text } => wide
                .whitespace_nowrap()
                .pl(px(f32::from(space::S8)))
                .text_color(self.colour(flag.token()))
                .child(display(text)),
            RowView::Hunk { header, folded } => wide
                .bg(self.colour(Token::Deck))
                .text_color(self.colour(Token::InkMuted))
                .child(display(&format!(
                    "{} {header}",
                    if *folded { "+" } else { "-" }
                ))),
            RowView::Gap { lines } => {
                wide.text_color(self.colour(Token::InkMuted))
                    .child(display(&format!(
                        "\u{22ef} {lines} hidden line{}",
                        if *lines == 1 { "" } else { "s" }
                    )))
            }
            RowView::Line { cell, .. } => wide
                .child(self.number(cell.number, cell.tone, marked, cell.finding))
                .child(self.text(cell)),
            RowView::Split { left, right } => wide
                .child(self.half(left.as_ref(), marked))
                .child(self.half(right.as_ref(), marked)),
        }
    }

    fn mark_colour(&self, mark: Mark) -> gpui::Rgba {
        match mark {
            Mark::None => self.colour(Token::Deck),
            Mark::Added => self.colour(Token::StatusDone),
            Mark::Removed => self.colour(Token::StatusFailed),
            Mark::Changed => self.colour(Token::StatusAttention),
        }
    }

    fn row(&self, view: &RowView, mark: Mark, index: usize) -> Div {
        let selected = self
            .state
            .selection()
            .is_some_and(|(first, last)| (first..=last).contains(&index));
        let marked = index == self.state.cursor() || selected;
        let row = div()
            .flex()
            .flex_row()
            .flex_none()
            .w_full()
            .h(px(f32::from(self.config.row_height)))
            .child(
                div()
                    .w(px(self.config.bar_width))
                    .h_full()
                    .flex_none()
                    .bg(
                        cursor_bar(index, self.state.cursor(), self.state.selection())
                            .map_or_else(|| self.mark_colour(mark), |token| self.colour(token)),
                    ),
            )
            .child(self.body(view, marked));
        if marked {
            row.bg(self.colour(Token::Selected))
        } else {
            row
        }
    }

    fn minimap(&self) -> Div {
        let buckets: Vec<Div> = self
            .state
            .minimap(self.rows)
            .into_iter()
            .map(|mark| div().w_full().flex_1().bg(self.mark_colour(mark)))
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.config.minimap_width))
            .h_full()
            .children(buckets)
    }
}

impl Pane<AnyElement> for DiffPane {
    fn title(&self) -> String {
        format!("diff ({} files)", self.state.files().len())
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let Some(command) = command(key) else {
            return KeyOutcome::Ignored;
        };
        self.refused = if let Command::Patch(action) = command {
            if !self.scope.patchable() {
                Some("switch to uncommitted to stage or revert")
            } else if action == PatchAction::Revert && self.state.cursor_hunk_hides_changes() {
                Some("this hunk has hidden lines: press a to see them before reverting")
            } else {
                None
            }
        } else {
            None
        };
        if self.refused.is_some() {
            return KeyOutcome::Consumed;
        }
        let turn = self.turn.as_ref().filter(|_| self.scope == Scope::Turn);
        let asked = if command == Command::SwitchScope {
            Some(Effect::Scope(next_scope(self.scope)))
        } else if command == Command::OlderTurn {
            turn.and_then(|turn| turn.older).map(Effect::Turn)
        } else if command == Command::NewerTurn {
            turn.and_then(|turn| turn.newer).map(Effect::Turn)
        } else {
            None
        };
        if let Some(effect) = asked {
            self.effects.push(effect);
            return KeyOutcome::Consumed;
        }
        let effect = apply(&mut self.state, command, self.rows);
        if effect == Effect::Follow {
            self.follow = !self.follow;
        }
        if effect != Effect::None {
            self.effects.push(effect);
        }
        KeyOutcome::Consumed
    }

    fn resized(&mut self, size: Size) {
        self.rows = rows_that_fit(size.height, self.config.row_height);
    }

    fn view(&mut self) -> AnyElement {
        let top = self.state.top();
        let marks = self.state.gutter_marks(self.rows);
        let mode = self.state.mode();
        let views: Vec<(RowView, Mark)> = self
            .state
            .visible(self.rows)
            .iter()
            .zip(marks)
            .filter_map(|(row, mark)| {
                Some((
                    row_view(
                        self.state.files(),
                        self.state.findings(),
                        row,
                        mode,
                        (&mut self.cache, &mut self.syntax),
                    )?,
                    mark,
                ))
            })
            .collect();
        let rows: Vec<Div> = views
            .iter()
            .enumerate()
            .map(|(offset, (view, mark))| self.row(view, *mark, top.saturating_add(offset)))
            .collect();
        let all_hidden = self.state.layout().is_empty() && !self.state.files().is_empty();
        let rows = if all_hidden {
            vec![
                div()
                    .px(px(f32::from(space::S8)))
                    .text_color(self.colour(Token::InkMuted))
                    .child("every change is hidden: press a to see everything"),
            ]
        } else {
            rows
        };
        div()
            .size_full()
            .flex()
            .flex_row()
            .font_family(self.config.font_family.clone())
            .text_size(px(self.config.font_size))
            .line_height(px(f32::from(self.config.row_height)))
            .font_features(if self.config.ligatures {
                FontFeatures::default()
            } else {
                FontFeatures::disable_ligatures()
            })
            .bg(self.colour(Token::Deck))
            .text_color(self.colour(Token::Ink))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_hidden()
                    .children(rows),
            )
            .child(self.minimap())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::{BlockNote, FileNote, HideReason, HunkNote};
    use pretty_assertions::assert_eq;

    use super::*;

    fn press(pane: &mut DiffPane, name: &str, modifiers: ob_gui_api::Modifiers) -> Vec<Effect> {
        pane.key(&Key {
            name: name.to_owned(),
            modifiers,
        });
        pane.take_effects()
    }

    #[test]
    fn hunks_are_patched_only_in_the_uncommitted_scope() {
        let files = vec![file("a.rs", "one")];
        let mut pane = DiffPane::new(files.clone(), Theme::darcula(), DiffConfig::default());
        let none = ob_gui_api::Modifiers::NONE;
        press(&mut pane, "n", none);
        let on_branch = (press(&mut pane, "s", none), pane.refused());
        let switched = press(&mut pane, "t", none);
        pane.show(Scope::Uncommitted, files, Vec::new());
        let staged = press(&mut pane, "s", none);

        assert_eq!(
            (
                on_branch,
                switched,
                matches!(
                    staged.as_slice(),
                    [Effect::Patch {
                        action: PatchAction::Stage,
                        ..
                    }]
                )
            ),
            (
                (Vec::new(), Some("switch to uncommitted to stage or revert")),
                vec![Effect::Scope(Scope::Uncommitted)],
                true
            )
        );
    }

    #[test]
    fn a_hunk_with_hidden_lines_is_not_reverted() {
        let files = ob_diff::parse_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n-use a;\n+use b;\n one\n-two\n+three\n",
        )
        .unwrap_or_default();
        let block = |reason| BlockNote { reason, note: None };
        let focus = vec![Some(FileFocus {
            note: FileNote {
                path: "a.rs".to_owned(),
                hidden: false,
                reason: None,
                same_as: None,
                hunks: vec![HunkNote {
                    blocks: vec![block(Some(HideReason::Imports)), block(None)],
                }],
            },
            context: 1,
            relaxed_context: 3,
        })];
        let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
        pane.show(Scope::Uncommitted, files, Vec::new());
        pane.refresh(pane.state().files().to_vec(), focus);
        press(&mut pane, "n", ob_gui_api::Modifiers::NONE);
        let effects = press(&mut pane, "r", ob_gui_api::Modifiers::SHIFT);

        assert_eq!((effects, pane.refused().is_some()), (Vec::new(), true));
    }

    #[test]
    fn shifted_brackets_ask_for_the_turns_beside_the_one_shown() {
        let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
        pane.show(Scope::Turn, Vec::new(), Vec::new());
        pane.describe(
            Some(TurnSpan {
                at: 2,
                latest: false,
                clock: "10:00".to_owned(),
                older: Some(1),
                newer: None,
            }),
            None,
        );
        let shift = ob_gui_api::Modifiers::SHIFT;

        assert_eq!(
            (
                press(&mut pane, "[", shift),
                press(&mut pane, "{", ob_gui_api::Modifiers::NONE),
                press(&mut pane, "]", shift),
                pane.pinned()
            ),
            (
                vec![Effect::Turn(1)],
                vec![Effect::Turn(1)],
                Vec::new(),
                Some(2)
            )
        );
    }

    #[test]
    fn only_whole_rows_count_and_there_is_always_one() {
        assert_eq!(
            [
                rows_that_fit(100, 20),
                rows_that_fit(119, 20),
                rows_that_fit(0, 20),
                rows_that_fit(50, 0),
            ],
            [5, 5, 1, 50]
        );
    }

    fn file(path: &str, line: &str) -> FileDiff {
        ob_diff::parse_diff(&format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+{line}\n"
        ))
        .unwrap_or_default()
        .remove(0)
    }

    #[test]
    fn following_moves_to_the_changed_file_and_not_following_stays() {
        let key = Key {
            name: "f".to_owned(),
            modifiers: ob_gui_api::Modifiers::NONE,
        };
        let before = vec![file("a.rs", "x"), file("b.rs", "y")];
        let after = vec![file("a.rs", "x"), file("b.rs", "z")];
        let mut pane = DiffPane::new(before.clone(), Theme::darcula(), DiffConfig::default());
        pane.refresh(after.clone(), Vec::new());
        let stayed = pane.state().current_file();
        pane.set_files(before, Vec::new());
        pane.key(&key);
        pane.refresh(after, Vec::new());
        assert_eq!(
            (stayed, pane.following(), pane.state().current_file()),
            (Some(0), true, Some(1))
        );
    }

    #[test]
    fn drawn_text_keeps_its_spaces_and_expands_tabs() {
        assert_eq!(display("a b\tc"), "a\u{a0}b\u{a0}\u{a0}\u{a0}\u{a0}c");
    }

    #[test]
    fn only_the_cursor_inside_a_selection_has_its_own_bar() {
        let got = [(3, Some((1, 3))), (3, None), (2, Some((1, 3)))]
            .map(|(index, selection)| cursor_bar(index, 3, selection));

        assert_eq!(got, [Some(Token::InkBright), None, None]);
    }

    #[test]
    fn a_diff_line_is_coloured_by_its_tone() {
        let syntax = Some(Token::SyntaxKeyword);
        let cases = [
            (
                Tone::Context,
                (Token::Deck, syntax, Token::InkMuted, "\u{a0}\u{a0}"),
                [None, None],
            ),
            (
                Tone::Added,
                (
                    Token::DiffAdded,
                    Some(Token::InkBright),
                    Token::InkBright,
                    "+\u{a0}",
                ),
                [Some(Token::DiffAdded), None],
            ),
            (
                Tone::Removed,
                (
                    Token::Deck,
                    Some(Token::InkMuted),
                    Token::InkMuted,
                    "\u{2212}\u{a0}",
                ),
                [None, None],
            ),
        ];
        for (tone, drawn, numbers) in cases {
            assert_eq!(
                (
                    grounds(tone).0,
                    text_token(tone, syntax),
                    gutter_token(tone),
                    sign(tone)
                ),
                drawn,
                "{tone:?}"
            );
            assert_eq!(
                [false, true].map(|marked| number_ground(tone, marked)),
                numbers,
                "{tone:?}"
            );
        }
    }
}
