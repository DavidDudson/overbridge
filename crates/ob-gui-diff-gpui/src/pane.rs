//! State and logic stay in `ob-gui-diff`; only this file of the crate names the toolkit.

use std::cell::Cell as Shared;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, FontFeatures, FontWeight, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, SharedString, Styled as _, Window, canvas, div, px, rgb,
};
use ob_action::{Scope, TurnSpan};
use ob_diff::{FileDiff, FileStatus};
use ob_diffview::{HunkId, Mode, Row, SpanCache};
use ob_gui_api::control_ids::{
    ControlId, DIFF_CANCEL_DRAFT, DIFF_CARD_COMMENT, DIFF_CARD_DISCARD, DIFF_CARD_EDIT,
    DIFF_CARD_TOGGLE, DIFF_COMMAND, DIFF_COMMENT, DIFF_EXTEND, DIFF_FILE, DIFF_FILE_LIST, DIFF_GAP,
    DIFF_HIDDEN, DIFF_HUNK, DIFF_ITEM, DIFF_LINE, DIFF_LIST_ROW, DIFF_MINIMAP, DIFF_OPEN_FILE,
    DIFF_REPLY, DIFF_RESOLVE_THREAD, DIFF_SAVE_DRAFT, DIFF_SEND_COMMENTS, DIFF_SUBMIT_REVIEW,
    DIFF_THREAD_FOLD, DIFF_THREADS,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Key, KeyOutcome, Pane, Size, Theme, Token};
use ob_gui_diff::{
    Card, CardAct, CardId, CodeRef, Columns, Comment, DiffPrefs, DiffState, FileFocus, Findings,
    HunkIndex, ListRow, Mark, PatchAction, RepoSection, Risks, Side, TAB_COLUMNS, Threads, Trail,
    Typed, Viewed, head_parts, line_breaks, list_rows, pending_only, repo_of, type_into,
};
use ob_proto::gui::ItemStatus;

use crate::keys::{Command, Effect, Event, OpenIn, apply, command, next_scope};
use crate::rows::{
    Cell, HiddenFile, RowView, Segment, Tone, annotated, hidden_view, index_tag, item_view,
    risk_view, row_view, thread_view, why_view, wrap_segments,
};
use crate::syntax::{Job, Mail, Syntax};
use ob_syntax::Highlights;

const DRAFT_COLUMNS: usize = 48;
const SIGN_COLUMNS: usize = 2;
const COMMENT_LINES: usize = 3;
const COMMENT_GLYPH: &str = "\u{25c6}";

#[derive(Debug, Clone)]
pub struct DiffConfig {
    pub font_family: SharedString,
    /// Pixels.
    pub font_size: f32,
    pub ligatures: bool,
    /// Pixels.
    pub row_height: u16,
    /// Pixels.
    pub number_width: f32,
    /// Pixels.
    pub bar_width: f32,
    /// Pixels.
    pub minimap_width: f32,
    /// Word-diff pairs kept between frames.
    pub span_cache: usize,
    /// Per hunk side; zero turns highlighting off.
    pub syntax_max_bytes: usize,
    /// What colours each language; none draws every file plain.
    pub highlights: Highlights,
    /// Reload period in follow mode.
    pub follow_interval_ms: u64,
    /// Records a press on a control of the pane, whose log the host holds.
    pub record: fn(ControlId, &Window, &App),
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
            highlights: Highlights::NONE,
            follow_interval_ms: 2000,
            record: |_, _, _| {},
        }
    }
}

fn lines_f32(lines: usize) -> f32 {
    f32::from(u16::try_from(lines).unwrap_or(u16::MAX))
}

/// Whole cells of `advance` pixels in `pixels`, at least one.
fn whole_columns(pixels: f32, advance: f32) -> usize {
    let cells = (pixels / advance.max(1.0)).floor().max(1.0);
    format!("{cells:.0}").parse().unwrap_or(1)
}

/// At least one.
fn rows_that_fit(pixels: u32, row_height: u16) -> usize {
    let rows = pixels.checked_div(u32::from(row_height)).unwrap_or(pixels);
    usize::try_from(rows).unwrap_or(usize::MAX).max(1)
}

/// Index in `new` of the first file not identical in `old`.
fn first_changed(old: &[FileDiff], new: &[FileDiff]) -> Option<usize> {
    new.iter().position(|file| !old.contains(file))
}

/// Whether a row has a number to comment on for each side.
fn two_sided(view: &RowView, mode: Mode) -> bool {
    mode == Mode::Words || matches!(view, RowView::Split { .. })
}

/// Green and red as in difftastic, over any syntax colour, which only unchanged lines take; `None` inherits the pane's.
const fn text_token(tone: Tone, syntax: Option<Token>) -> Option<Token> {
    match tone {
        Tone::Context => syntax,
        Tone::Changed => None,
        Tone::Added => Some(Token::DiffAddedInk),
        Tone::Removed => Some(Token::DiffRemovedInk),
    }
}

const fn gutter_token(tone: Tone) -> Token {
    match tone {
        Tone::Added => Token::DiffAddedInk,
        Tone::Removed => Token::DiffRemovedInk,
        Tone::Changed => Token::InkBright,
        Tone::Context => Token::InkMuted,
    }
}

const fn weight(changed: bool) -> FontWeight {
    if changed {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    }
}

/// Bold does not show on a space, so a changed run of them is underlined.
fn underlined(changed: bool, text: &str) -> bool {
    changed && text.trim().is_empty()
}

/// The cursor row in a selection gets a bright bar, so the moving end stays visible.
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
        Tone::Changed => "~\u{a0}",
    }
}

/// Tabs become spaces, and spaces do not collapse.
fn display(text: &str) -> String {
    text.replace('\t', &" ".repeat(TAB_COLUMNS))
        .replace(' ', "\u{a0}")
}

#[path = "comment_box.rs"]
mod comment_box;

#[derive(Debug)]
struct Reply {
    thread: String,
    about: String,
    body: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pick {
    /// The wheel over the diff, in pixels; positive is toward the top.
    Wheel(f32),
    /// The wheel over the file column.
    ColumnWheel(f32),
    List,
    Row(usize),
    File(usize),
    Hidden(usize),
    Item(usize),
    Gap(usize),
    Thread(usize),
    Threads,
    /// A button of a finding's card, which the host carries out.
    Card(CardId, CardAct),
    Comment(usize, Side),
    Send,
    /// A row the cursor moves to.
    Line(usize),
    /// The pointer held down over another row.
    Drag(usize),
    /// The press on a row ended.
    Release(usize),
    /// A shift press: the selection reaches this row.
    Extend(usize),
    SaveDraft,
    CancelDraft,
    Submit(Event),
    Hunk(usize),
    /// A bucket of the minimap and how many it was drawn with.
    Minimap(usize, usize),
    /// Does what the command's key does.
    Command(Command),
    /// Opens a file of the diff, at a line when a row gave one.
    Open {
        file: FileKey,
        line: Option<usize>,
        target: OpenIn,
    },
}

/// A file by repo and path, so a pick made before a re-read still names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileKey(u64);

impl FileKey {
    #[must_use]
    pub fn of(repo: &str, path: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        (repo, path).hash(&mut hasher);
        Self(hasher.finish())
    }
}

/// A drawn row that stands for a file, and a line of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowTarget {
    pub row: usize,
    pub file: FileKey,
    pub line: Option<usize>,
}

/// Wraps a row in the host's context menu.
pub type RowMenu = Rc<dyn Fn(RowTarget, AnyElement) -> AnyElement>;

impl Pick {
    /// `None` for the wheel, which presses nothing.
    const fn control(self) -> Option<ControlId> {
        match self {
            Self::Wheel(_) | Self::ColumnWheel(_) | Self::Drag(_) | Self::Release(_) => None,
            Self::Extend(_) => Some(DIFF_EXTEND),
            Self::SaveDraft => Some(DIFF_SAVE_DRAFT),
            Self::CancelDraft => Some(DIFF_CANCEL_DRAFT),
            Self::Submit(_) => Some(DIFF_SUBMIT_REVIEW),
            Self::List => Some(DIFF_FILE_LIST),
            Self::Row(_) => Some(DIFF_LIST_ROW),
            Self::File(_) => Some(DIFF_FILE),
            Self::Hidden(_) => Some(DIFF_HIDDEN),
            Self::Card(_, act) => Some(match act {
                CardAct::Toggle => DIFF_CARD_TOGGLE,
                CardAct::Comment => DIFF_CARD_COMMENT,
                CardAct::Edit => DIFF_CARD_EDIT,
                CardAct::Discard => DIFF_CARD_DISCARD,
            }),
            Self::Item(_) => Some(DIFF_ITEM),
            Self::Gap(_) => Some(DIFF_GAP),
            Self::Thread(_) => Some(DIFF_THREAD_FOLD),
            Self::Threads => Some(DIFF_THREADS),
            Self::Comment(..) => Some(DIFF_COMMENT),
            Self::Send => Some(DIFF_SEND_COMMENTS),
            Self::Line(_) => Some(DIFF_LINE),
            Self::Hunk(_) => Some(DIFF_HUNK),
            Self::Minimap(..) => Some(DIFF_MINIMAP),
            Self::Command(Command::Reply) => Some(DIFF_REPLY),
            Self::Command(Command::ResolveThread) => Some(DIFF_RESOLVE_THREAD),
            Self::Command(_) => Some(DIFF_COMMAND),
            Self::Open { .. } => Some(DIFF_OPEN_FILE),
        }
    }
}

#[derive(Clone, Copy)]
struct Gutter<'a> {
    index: usize,
    old: bool,
    new: bool,
    on_pick: Option<&'a OnPick>,
    /// Set where the row's file can be opened.
    open: Option<(&'a OnPick, FileKey)>,
}

#[derive(Debug, PartialEq)]
struct StripLine {
    token: Token,
    text: String,
    pick: Option<Pick>,
}

const fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn tail(body: &str) -> String {
    let skip = body.chars().count().saturating_sub(DRAFT_COLUMNS);
    body.chars().skip(skip).collect()
}

pub type OnPick = Rc<dyn Fn(Pick, &mut Window, &mut App)>;

const fn status_token(status: char) -> Token {
    match status {
        'A' => Token::StatusDone,
        'D' => Token::StatusFailed,
        _ => Token::StatusAttention,
    }
}

fn bar_text(
    repos: &[RepoSection],
    current: Option<usize>,
    files: usize,
) -> (String, Option<String>) {
    let place = current.map_or_else(
        || "No files".to_owned(),
        |file| {
            let repo = repo_of(repos, file).map_or("", |repo| repo.name.as_str());
            format!("{repo} \u{b7} {} of {files} files", file.saturating_add(1))
        },
    );
    let failed = repos.iter().filter(|repo| repo.error.is_some()).count();
    let failure = (failed > 0).then(|| format!("{failed} of {} repos failed", repos.len()));
    (place, failure)
}

/// The whole rows `rest` and `pixels` come to, down positive; the remainder waits in `rest`.
fn wheel_rows(rest: &mut f32, pixels: f32, row_height: u16) -> i32 {
    let height = f32::from(row_height.max(1));
    if *rest * pixels > 0.0 {
        *rest = 0.0;
    }
    *rest -= pixels;
    let whole = (*rest / height).trunc();
    *rest = whole.mul_add(-height, *rest);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a wheel delta is a few rows"
    )]
    let rows = whole as i32;
    rows
}

fn edit_step(command: Command) -> Option<bool> {
    matches!(command, Command::OlderEdit | Command::NewerEdit)
        .then_some(command == Command::OlderEdit)
}

/// The lines of the diff one drawn row shows, and where the row ends, in pixels under the first.
#[derive(Debug, Clone, PartialEq)]
struct Framed {
    bottom: f32,
    lines: [Option<(HunkId, usize)>; 2],
}

const fn framed_lines(row: &Row) -> [Option<(HunkId, usize)>; 2] {
    match *row {
        Row::Context { id, line, .. } | Row::Removed { id, line } | Row::Added { id, line } => {
            [Some((id, line)), None]
        }
        Row::Pair { id, removed, added } => [
            match removed {
                Some(line) => Some((id, line)),
                None => None,
            },
            match added {
                Some(line) => Some((id, line)),
                None => None,
            },
        ],
        Row::File { .. }
        | Row::Item { .. }
        | Row::Note { .. }
        | Row::Loose { .. }
        | Row::Thread { .. }
        | Row::Hidden { .. }
        | Row::Why { .. }
        | Row::Risk { .. }
        | Row::Hunk { .. }
        | Row::Gap { .. } => [None, None],
    }
}

#[derive(Debug)]
pub struct DiffPane {
    read_only: bool,
    commenting: bool,
    comment_box: Option<comment_box::CommentBox>,
    /// The row a press for a comment began on.
    pressed: Option<usize>,
    state: DiffState,
    theme: Theme,
    config: DiffConfig,
    cache: SpanCache,
    syntax: Syntax,
    rows: usize,
    /// Includes the bar's row.
    fit: usize,
    /// The width of the rows and of one text cell, in pixels, as last laid out.
    measured: Rc<Shared<Option<(f32, f32)>>>,
    /// The height the rows had on screen, in pixels, as last laid out.
    painted: Rc<Shared<f32>>,
    /// The rows as last drawn.
    framed: Vec<Framed>,
    listing: Option<usize>,
    effects: Vec<Effect>,
    follow: bool,
    /// The choices last taken from or given to the host.
    synced: DiffPrefs,
    trail: Trail,
    scope: Scope,
    asked: Option<Scope>,
    refused: Option<&'static str>,
    missed: Option<String>,
    turn: Option<TurnSpan>,
    note: Option<String>,
    draft: Option<Comment>,
    reply: Option<Reply>,
    unposted: Option<(String, String)>,
    sending: Vec<Comment>,
    /// The next diff's repo sections, until it is taken.
    next_repos: Option<Vec<RepoSection>>,
    wheel: f32,
    column_wheel: f32,
    /// The file column's first row once wheeled, for the file that was current then.
    column_top: Option<(Option<usize>, usize)>,
}

impl DiffPane {
    /// Split view, sized to one row until the shell resizes it.
    #[must_use]
    pub fn new(files: Vec<FileDiff>, theme: Theme, config: DiffConfig) -> Self {
        let cache = SpanCache::new(config.span_cache);
        let syntax = Syntax::new(config.syntax_max_bytes, config.highlights);
        Self {
            read_only: false,
            commenting: false,
            comment_box: None,
            pressed: None,
            state: DiffState::new(files, Mode::Split),
            theme,
            config,
            cache,
            syntax,
            rows: 1,
            fit: 1,
            measured: Rc::default(),
            painted: Rc::default(),
            framed: Vec::new(),
            listing: None,
            effects: Vec::new(),
            follow: false,
            synced: DiffPrefs::default(),
            trail: Trail::default(),
            scope: Scope::Branch,
            asked: None,
            refused: None,
            missed: None,
            turn: None,
            note: None,
            draft: None,
            reply: None,
            unposted: None,
            sending: Vec::new(),
            next_repos: None,
            wheel: 0.0,
            column_wheel: 0.0,
            column_top: None,
        }
    }

    /// A read-only pane that takes comments of the pending review.
    #[must_use]
    pub const fn commenting(mut self) -> Self {
        self.commenting = true;
        self
    }

    /// The save the comment box asked for ended. A refused one keeps the text.
    pub fn saved(&mut self, accepted: bool) {
        comment_box::saved(self, accepted);
    }

    /// Keeps the diff, cursor, folds and follow mode.
    #[must_use]
    pub const fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Keeps the layout mode, folds and the cursor's place.
    pub fn set_files(&mut self, files: Vec<FileDiff>, focus: Vec<Option<FileFocus>>) {
        self.listing = None;
        let repos = self
            .next_repos
            .take()
            .unwrap_or_else(|| self.state.repos().to_vec());
        self.state = self.state.reloaded(files, focus, repos, self.rows);
        self.syntax.reset(self.state.texts());
        self.framed = Vec::new();
    }

    /// The lines of the diff that were wholly on screen in the last frame, by hunk and index in it. Empty until the
    /// rows are laid out at the size they are drawn for.
    #[must_use]
    pub fn read_lines(&self) -> Vec<(HunkId, usize)> {
        let columns = self.measured.get().map(|size| self.columns_for(size));
        if columns.is_none() || columns != self.state.columns() {
            return Vec::new();
        }
        let height = self.painted.get();

        self.framed
            .iter()
            .take_while(|row| row.bottom <= height)
            .flat_map(|row| row.lines)
            .flatten()
            .collect()
    }

    /// Names the repos of the diff about to be shown, which its files are matched by.
    pub fn expect_repos(&mut self, repos: &[RepoSection]) {
        self.next_repos = Some(repos.to_vec());
    }

    /// The picked layout, else unified in a narrow host and split in a wide one.
    pub fn fit_mode(&mut self, narrow: bool, picked: Option<Mode>) {
        let by_width = if narrow { Mode::Inline } else { Mode::Split };
        self.state.set_mode(picked.unwrap_or(by_width), self.rows);
    }

    #[must_use]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    #[must_use]
    pub fn hidden(&self) -> (usize, u64) {
        self.state.hidden()
    }

    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    #[must_use]
    pub const fn prefs(&self) -> DiffPrefs {
        DiffPrefs {
            everything: self.state.everything(),
            relaxed: self.state.relaxed(),
            threads_hidden: self.state.threads_hidden(),
            item_names: self.state.item_names(),
            signatures: self.state.signatures(),
            highlight: self.state.highlight(),
            matters: self.state.matters(),
            // A read only pane cannot follow, so it leaves the choice as it was.
            follow: if self.read_only {
                self.synced.follow
            } else {
                self.follow
            },
        }
    }

    /// Takes the shared choices, unless the user changed this pane's since the last call: then those
    /// are returned, to be shared instead.
    pub fn sync_prefs(&mut self, shared: DiffPrefs) -> Option<DiffPrefs> {
        let mine = self.prefs();
        if mine != self.synced {
            self.synced = mine;
            return Some(mine);
        }
        if shared != mine {
            self.state.set_view(shared, self.rows);
            self.follow = shared.follow && !self.read_only;
            self.synced = shared;
        }
        None
    }

    pub fn toggle_everything(&mut self) {
        self.refused = None;
        self.state.toggle_everything(self.rows);
    }

    /// Keeps viewed marks from now on: `reviews` names each file's review.
    pub fn set_viewed(&mut self, reviews: Vec<String>, viewed: Viewed) {
        self.state.set_viewed(reviews, viewed, self.rows);
    }

    pub fn toggle_relaxed(&mut self) {
        self.refused = None;
        self.state.toggle_relaxed(self.rows);
    }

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

    /// Kept over later reloads. True when they differ from those shown.
    pub fn set_findings(&mut self, findings: Findings) -> bool {
        self.state.set_findings(findings, self.rows)
    }

    pub fn set_threads(&mut self, threads: Threads) -> bool {
        self.state.set_threads(threads, self.rows)
    }

    pub fn set_risks(&mut self, risks: Risks) -> bool {
        self.state.set_risks(risks, self.rows)
    }

    /// In file order. True when they changed.
    pub fn set_repos(&mut self, repos: Vec<RepoSection>) -> bool {
        if self.state.repos() == repos {
            return false;
        }
        self.state.set_repos(repos);
        self.listing = None;
        self.fit_rows();
        true
    }

    #[must_use]
    pub fn list(&self) -> Vec<ListRow> {
        list_rows(self.state.files(), self.state.repos())
    }

    #[must_use]
    pub fn listing(&self) -> Option<usize> {
        let last = self.list().len().saturating_sub(1);
        self.listing.map(|at| at.min(last))
    }

    /// True while it holds a comment or reply that only this pane has.
    #[must_use]
    pub fn has_drafts(&self) -> bool {
        self.writing() || !self.state.comments().items().is_empty()
    }

    #[must_use]
    pub const fn writing(&self) -> bool {
        self.draft.is_some() || self.reply.is_some() || self.comment_box.is_some()
    }

    pub fn write(&mut self, name: &str, typed: Option<&str>) {
        if self.comment_box.is_some() {
            comment_box::write_box(self, name, typed);
            return;
        }
        if self.reply.is_some() {
            self.write_reply(name, typed);
            return;
        }
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        match type_into(&mut draft.body, name, typed) {
            Typed::Writing => {}
            Typed::Save => {
                if let Some(draft) = self.draft.take() {
                    self.state.save_comment(draft);
                }
            }
            Typed::Cancel => self.draft = None,
        }
        self.keep_in_view();
    }

    fn write_reply(&mut self, name: &str, typed: Option<&str>) {
        let Some(reply) = self.reply.as_mut() else {
            return;
        };
        match type_into(&mut reply.body, name, typed) {
            Typed::Writing => {}
            Typed::Save => {
                if let Some(reply) = self.reply.take()
                    && !reply.body.trim().is_empty()
                {
                    self.unposted = Some((reply.thread.clone(), reply.body.clone()));
                    self.effects.push(Effect::ThreadReply {
                        thread: reply.thread,
                        about: reply.about,
                        body: reply.body,
                    });
                }
            }
            Typed::Cancel => self.reply = None,
        }
        self.keep_in_view();
    }

    fn ask_thread(&mut self, command: Command) {
        let Some(at) = self.state.thread_at_cursor() else {
            return;
        };
        let thread = at.thread.id.clone();
        let about = format!("{} {}", at.repo, at.thread.path).replace(char::is_control, " ");
        if command == Command::Reply {
            let body = self
                .unposted
                .as_ref()
                .filter(|(kept, _)| *kept == thread)
                .map_or_else(String::new, |(_, body)| body.clone());
            self.reply = Some(Reply {
                thread,
                about,
                body,
            });
        } else if !at.thread.resolved {
            self.effects.push(Effect::ThreadResolve { thread, about });
        }
        self.keep_in_view();
    }

    pub fn replied(&mut self, thread: &str) {
        if self
            .unposted
            .as_ref()
            .is_some_and(|(kept, _)| kept == thread)
        {
            self.unposted = None;
        }
    }

    pub fn sent(&mut self, accepted: bool) {
        let sent = std::mem::take(&mut self.sending);
        if accepted {
            self.state.remove_sent_comments(&sent);
        }
        self.keep_in_view();
    }

    fn draft_key(&mut self, key: &Key) -> KeyOutcome {
        let other = self.reply.is_some() || self.comment_box.is_some();
        if command(key) == Some(Command::Send) && !other {
            self.send();
        } else {
            self.write(&key.name, None);
        }
        KeyOutcome::Consumed
    }

    fn commit_draft(&mut self) {
        if let Some(draft) = self.draft.take() {
            self.state.save_comment(draft);
        }
    }

    fn send(&mut self) {
        if !self.sending.is_empty() {
            return;
        }
        self.commit_draft();
        if let Some(text) = self.state.comment_request() {
            let notes = self.state.comment_notes();
            self.sending = self.state.comments().items().to_vec();
            self.effects.push(Effect::Send { text, notes });
        }
        self.keep_in_view();
    }

    fn asked_of_shell(&self, command: Command) -> Option<Effect> {
        let turn = self.turn.as_ref().filter(|_| self.scope == Scope::Turn);
        if command == Command::SwitchScope {
            Some(Effect::Scope(next_scope(self.asked.unwrap_or(self.scope))))
        } else if command == Command::OlderTurn {
            turn.and_then(|turn| turn.older).map(Effect::Turn)
        } else if command == Command::NewerTurn {
            turn.and_then(|turn| turn.newer).map(Effect::Turn)
        } else {
            None
        }
    }

    fn keep_in_view(&mut self) {
        self.fit_rows();
        self.state.keep_cursor_in_view(self.rows);
    }

    fn cursor_comment_lines(&self) -> Vec<StripLine> {
        let line = |token, text| StripLine {
            token,
            text,
            pick: None,
        };
        let items = self.state.comments().items();
        let here = self.state.comments_at_cursor();
        let mut lines: Vec<StripLine> = here
            .iter()
            .take(COMMENT_LINES)
            .filter_map(|index| {
                let body = &items.get(*index)?.body;
                let text = format!("{COMMENT_GLYPH} {body}");
                Some(line(Token::InkBright, text))
            })
            .collect();
        let more = here.len().saturating_sub(COMMENT_LINES);
        if more > 0 {
            lines.push(line(Token::InkMuted, format!("+{more} more here")));
        }
        lines
    }

    /// What the thread under the cursor can be asked to do.
    fn thread_lines(&self) -> Vec<StripLine> {
        let Some(at) = self.state.thread_at_cursor() else {
            return Vec::new();
        };
        let line = |text: &str, command| StripLine {
            token: Token::InkBright,
            text: text.to_owned(),
            pick: Some(Pick::Command(command)),
        };
        if self.commenting && pending_only(&at.thread) {
            return vec![
                line("Edit draft", Command::Reply),
                line("Discard draft", Command::ResolveThread),
            ];
        }
        let resolve =
            (!at.thread.resolved).then(|| line("Resolve this thread", Command::ResolveThread));
        [Some(line("Reply to this thread", Command::Reply)), resolve]
            .into_iter()
            .flatten()
            .collect()
    }

    fn compose_lines(&self) -> Vec<StripLine> {
        let line = |token, text| StripLine {
            token,
            text,
            pick: None,
        };
        let mut lines = Vec::new();
        if let Some(open) = comment_box::box_lines(self) {
            lines.extend(open);
        } else if let Some(reply) = &self.reply {
            lines.push(line(Token::InkMuted, format!("Reply on {}", reply.about)));
            lines.push(line(Token::InkBright, format!("> {}_", tail(&reply.body))));
        } else if let Some(draft) = &self.draft {
            let removed = match draft.side {
                Side::Old => "removed ",
                Side::New => "",
            };
            lines.push(line(
                Token::InkMuted,
                format!("Comment on {} {removed}line {}", draft.path, draft.no),
            ));
            lines.push(line(Token::InkBright, format!("> {}_", tail(&draft.body))));
        } else {
            lines.extend(self.thread_lines());
            lines.extend(self.cursor_comment_lines());
            lines.extend(comment_box::submit_lines(self));
        }
        lines
    }

    fn strip(&self) -> Vec<StripLine> {
        if self.listing.is_some() {
            return Vec::new();
        }
        let line = |token, text| StripLine {
            token,
            text,
            pick: None,
        };
        let items = self.state.comments().items();
        let mut lines = Vec::new();
        if let Some(missed) = &self.missed {
            lines.push(line(Token::StatusAttention, missed.clone()));
        }
        lines.extend(self.compose_lines());
        if !items.is_empty() {
            let outdated = self.state.outdated_comments();
            let gone = if outdated == 0 {
                String::new()
            } else if self.scope == Scope::Branch {
                format!(" \u{b7} {outdated} outdated")
            } else {
                format!(" \u{b7} {outdated} not in this view")
            };
            let action = if self.sending.is_empty() {
                ""
            } else {
                " \u{b7} Sending…"
            };
            lines.push(StripLine {
                token: Token::InkMuted,
                text: format!(
                    "{} comment{}{action}{gone}",
                    items.len(),
                    plural(items.len())
                ),
                pick: Some(Pick::Send),
            });
        }
        lines
    }

    pub fn pick(&mut self, pick: Pick) {
        match pick {
            Pick::Wheel(pixels) => self.wheel_body(pixels),
            Pick::Open { file, line, target } => {
                if let Some(file) = self.find(file) {
                    self.effects.push(Effect::Edit { file, line, target });
                }
            }
            Pick::ColumnWheel(pixels) => self.wheel_column(pixels),
            Pick::Comment(row, side) if self.commenting => {
                self.pressed = None;
                self.state.clear_selection();
                self.state.pick_row(row, self.rows);
                comment_box::open_box(self, row, row, Some(side));
            }
            Pick::Comment(..) | Pick::Send if self.read_only => {}
            Pick::Drag(row) => self.drag_to(row),
            Pick::Release(row) => {
                if self.pressed.take().is_some() {
                    self.drag_to(row);
                    comment_box::open_box_here(self, None);
                }
            }
            Pick::Extend(row) => {
                self.pressed = None;
                self.drag_to(row);
                comment_box::open_box_here(self, None);
            }
            Pick::Card(..) => {}
            Pick::SaveDraft => comment_box::save_box(self),
            Pick::CancelDraft => comment_box::close_box(self),
            Pick::Submit(event) => comment_box::submit(self, event),
            Pick::Comment(row, side) => {
                self.commit_draft();
                self.state.pick_row(row, self.rows);
                self.draft = self.state.draft_comment(side);
                self.keep_in_view();
            }
            Pick::Send => self.send(),
            Pick::List if self.listing.is_some() => self.listing = None,
            Pick::List => self.open_list(),
            Pick::Row(row) => self.jump_to(row),
            Pick::File(file) => {
                self.listing = None;
                self.goto_file(file);
            }
            Pick::Hidden(row) => {
                self.state.pick_row(row, self.rows);
                self.state.toggle_hidden(self.rows);
            }
            Pick::Item(row) => {
                self.state.pick_row(row, self.rows);
                self.state.goto_item(self.rows);
            }
            Pick::Gap(row) => {
                self.state.pick_row(row, self.rows);
                self.state.open_gap(self.rows);
            }
            Pick::Thread(row) => {
                self.state.pick_row(row, self.rows);
                self.state.toggle_thread(self.rows);
            }
            Pick::Threads => self.state.toggle_threads(self.rows),
            Pick::Line(row) => {
                if self.commenting {
                    self.state.clear_selection();
                }
                self.state.pick_row(row, self.rows);
                self.keep_in_view();
                self.pressed = self.commenting.then_some(row);
            }
            Pick::Hunk(row) => {
                self.state.pick_row(row, self.rows);
                self.run(Command::ToggleFold);
            }
            Pick::Minimap(bucket, buckets) => {
                self.state.pick_minimap(bucket, buckets, self.rows);
                self.keep_in_view();
            }
            Pick::Command(command) if self.read_only && command.needs_worktree() => {}
            Pick::Command(command) => {
                self.run(command);
            }
        }
    }

    /// Stretches the selection from the cursor's row to `row`.
    fn drag_to(&mut self, row: usize) {
        if !self.commenting || row == self.state.cursor() {
            return;
        }
        if self.state.selection().is_none() {
            self.state.toggle_selection();
        }
        self.state.pick_row(row, self.rows);
    }

    /// Forgets where the file column was wheeled to once the current file moves on.
    fn drop_stale_column(&mut self) {
        let current = self.state.current_file();
        self.column_top = self.column_top.filter(|(file, _)| *file == current);
    }

    fn wheel_body(&mut self, pixels: f32) {
        let rows = wheel_rows(&mut self.wheel, pixels, self.config.row_height);
        if rows == 0 {
            return;
        }
        let Some(at) = self.listing() else {
            let selected = self.state.selection();
            self.scroll(rows);
            if selected.is_some() && self.state.selection() != selected {
                self.state.toggle_selection();
            }
            return;
        };
        let last = self.list().len().saturating_sub(1);
        let by = isize::try_from(rows).unwrap_or(0);
        self.listing = Some(at.saturating_add_signed(by).min(last));
    }

    fn wheel_column(&mut self, pixels: f32) {
        let rows = wheel_rows(&mut self.column_wheel, pixels, self.config.row_height);
        if rows == 0 {
            return;
        }
        let by = isize::try_from(rows).unwrap_or(0);
        let last = self.state.listed().len().saturating_sub(self.column_rows());
        let top = self.column_first().saturating_add_signed(by).min(last);
        self.column_top = Some((self.state.current_file(), top));
    }

    fn column_rows(&self) -> usize {
        self.rows.saturating_sub(1).max(1)
    }

    /// The wheeled place while the current file stays, else the one that shows it.
    fn column_first(&self) -> usize {
        let rows = self.state.listed();
        let current = self.state.current_file();
        let visible = self.column_rows();
        if let Some((_, top)) = self.column_top.filter(|(file, _)| *file == current) {
            return top.min(rows.len().saturating_sub(visible));
        }
        let at = rows
            .iter()
            .position(|row| matches!(row, ListRow::File { file, .. } if Some(*file) == current))
            .unwrap_or(0);
        at.saturating_add(1).saturating_sub(visible)
    }

    fn open_list(&mut self) {
        self.commit_draft();
        let current = self.state.current_file();
        let row = self
            .list()
            .iter()
            .position(|row| matches!(row, ListRow::File { file, .. } if Some(*file) == current));
        self.listing = Some(row.unwrap_or(0));
    }

    /// A repo header jumps to its first file; a repo with none leaves the list open.
    fn jump_to(&mut self, row: usize) {
        let file = self
            .list()
            .into_iter()
            .skip(row)
            .take(2)
            .find_map(|row| match row {
                ListRow::File { file, .. } => Some(file),
                ListRow::Repo { .. } => None,
            });
        let empty = matches!(self.list().get(row), Some(ListRow::Repo { files: 0, .. }));
        if let Some(file) = file.filter(|_| !empty) {
            self.listing = None;
            self.goto_file(file);
        }
    }

    /// No diff key reaches the hunks the open list hides.
    fn list_key(&mut self, at: usize, key: &Key) -> KeyOutcome {
        if key.name == "escape" {
            self.listing = None;
            return KeyOutcome::Consumed;
        }
        if key.name == "enter" {
            self.jump_to(at);
            return KeyOutcome::Consumed;
        }
        let last = self.list().len().saturating_sub(1);
        match command(key) {
            None => return KeyOutcome::Ignored,
            Some(Command::Files) => self.listing = None,
            Some(Command::Down) => self.listing = Some(at.saturating_add(1).min(last)),
            Some(Command::Up) => self.listing = Some(at.saturating_sub(1)),
            Some(Command::PageDown) => {
                self.listing = Some(at.saturating_add(self.rows).min(last));
            }
            Some(Command::PageUp) => self.listing = Some(at.saturating_sub(self.rows)),
            Some(Command::Top) => self.listing = Some(0),
            Some(Command::Bottom) => self.listing = Some(last),
            Some(_) => {}
        }
        KeyOutcome::Consumed
    }

    fn fit_rows(&mut self) {
        let bar = usize::from(!self.state.repos().is_empty());
        let strip = self.strip().len();
        self.rows = self.fit.saturating_sub(bar).saturating_sub(strip).max(1);
    }

    pub fn view_picking(&mut self, on_pick: &OnPick) -> AnyElement {
        self.draw(Some(on_pick), None)
    }

    /// Also draws an open button on each file header and wraps each row of a file in `menu`.
    pub fn view_opening(&mut self, on_pick: &OnPick, menu: &RowMenu) -> AnyElement {
        self.draw(Some(on_pick), Some(menu))
    }

    /// The repo and path of `file`; None once the change deleted it.
    #[must_use]
    pub fn location(&self, file: usize) -> Option<(&str, &str)> {
        let diff = self.state.files().get(file)?;
        if diff.status == FileStatus::Deleted {
            return None;
        }
        let repo = repo_of(self.state.repos(), file).map_or("", |repo| repo.name.as_str());
        Some((repo, diff.path.as_str()))
    }

    #[must_use]
    pub fn file_key(&self, file: usize) -> Option<FileKey> {
        let (repo, path) = self.location(file)?;
        Some(FileKey::of(repo, path))
    }

    /// Where `file` is now; None once the diff no longer holds it.
    #[must_use]
    pub fn find(&self, file: FileKey) -> Option<usize> {
        (0..self.state.files().len()).find(|&at| self.file_key(at) == Some(file))
    }

    fn row_target(&self, row: usize) -> Option<RowTarget> {
        let (file, line) = self.state.row_target(row)?;
        let file = self.file_key(file)?;
        Some(RowTarget { row, file, line })
    }

    #[must_use]
    pub const fn scope(&self) -> Scope {
        self.scope
    }

    #[must_use]
    pub const fn turn(&self) -> Option<&TurnSpan> {
        self.turn.as_ref()
    }

    /// None outside the turn scope and for the newest turn, which a reload follows.
    #[must_use]
    pub fn pinned(&self) -> Option<u64> {
        self.turn
            .as_ref()
            .filter(|turn| !turn.latest)
            .map(|turn| turn.at)
    }

    /// Why the shown diff is empty, when the server says.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// True when changed.
    pub fn describe(&mut self, turn: Option<TurnSpan>, note: Option<String>) -> bool {
        let changed = (&self.turn, &self.note) != (&turn, &note);
        self.turn = turn;
        self.note = note;
        changed
    }

    fn refusal(&self, command: Command) -> Option<&'static str> {
        if command == Command::DropOutdated && self.scope != Scope::Branch {
            return Some("Switch to the branch scope to remove outdated comments");
        }
        let Command::Patch(action) = command else {
            return None;
        };
        if !self.scope.patchable() {
            return Some("Switch to uncommitted to stage or revert");
        }
        if action == PatchAction::Revert && self.state.cursor_hunk_hides_changes() {
            return Some("This hunk has hidden lines: show them before reverting");
        }
        if let Err(refusal) = self.state.cursor_patch() {
            return Some(refusal.message());
        }
        match (action, self.state.cursor_hunk_index()?) {
            (PatchAction::Stage, HunkIndex::Staged) => Some("This hunk is already staged"),
            (PatchAction::Unstage, HunkIndex::Unstaged) => Some("Nothing in this hunk is staged"),
            _ => None,
        }
    }

    pub fn goto_file(&mut self, file: usize) {
        self.state.open_file(file, self.rows);
    }

    /// Selects the code a list row is about. False when the diff does not hold it, which the pane then says.
    pub fn show_code(&mut self, code: &CodeRef) -> bool {
        self.listing = None;
        self.fit_rows();
        let missed = self.state.show_code(code, self.rows).err();
        self.missed = missed.map(|why| code.missed(why));
        // the sentence takes a row from the diff
        self.fit_rows();
        missed.is_none()
    }

    fn forget_missed(&mut self) {
        if self.missed.take().is_some() {
            self.fit_rows();
        }
    }

    /// What [`Self::show_code`] could not find, until the next key.
    #[must_use]
    pub fn missed(&self) -> Option<&str> {
        self.missed.as_deref()
    }

    pub fn set_trail(&mut self, trail: Trail) -> bool {
        if self.draft.is_some() {
            self.keep_trail(trail);
            return false;
        }
        let fresh = trail.seq != self.trail.seq;
        self.trail = trail;
        fresh && self.goto_latest()
    }

    pub fn keep_trail(&mut self, trail: Trail) {
        self.trail = Trail {
            seq: self.trail.seq,
            ..trail
        };
    }

    fn step_edit(&mut self, older: bool) {
        match self.trail.step(self.state.current_file(), older) {
            Some(file) => self.goto_edit(file),
            None => self.refused = Some("No recent edit in this diff"),
        }
    }

    fn goto_latest(&mut self) -> bool {
        let Some(file) = self.trail.latest.filter(|_| self.follow) else {
            return false;
        };
        self.listing = None;
        self.goto_edit(file);
        true
    }

    fn goto_edit(&mut self, file: usize) {
        self.state.goto_edit(file, self.rows);
    }

    #[must_use]
    pub const fn refused(&self) -> Option<&'static str> {
        self.refused
    }

    /// The cursor stays on its line when the new diff has it.
    pub fn show(&mut self, scope: Scope, files: Vec<FileDiff>, focus: Vec<Option<FileFocus>>) {
        self.scope = scope;
        self.refused = None;
        self.missed = None;
        self.refresh_in_place(files, focus);
    }

    /// Takes every change of the diff as new, such as another turn's.
    pub fn restart_edits(&mut self) {
        self.state.restart_edits();
    }

    /// For a diff that replaced the last one without an edit, such as another scope's.
    pub fn forget_edits(&mut self) {
        self.state.forget_edits();
    }

    #[must_use]
    pub const fn following(&self) -> bool {
        self.follow
    }

    #[must_use]
    pub const fn follow_interval(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.config.follow_interval_ms)
    }

    /// The cursor stays on its line when still present; in follow mode with no edit signal it moves to the first changed file. True when the diff differs from the one shown.
    pub fn refresh(&mut self, files: Vec<FileDiff>, focus: Vec<Option<FileFocus>>) -> bool {
        self.refresh_with(files, focus, self.follow && self.trail.seq.is_none())
    }

    /// [`Self::refresh`] without following a change, for a reload the user's own action caused.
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
        if files.as_slice() == self.state.source_files() {
            self.next_repos = None;
            let before = self.state.focus() != focus.as_slice();
            self.state.set_focus(focus, self.rows);
            if before {
                self.syntax.reset(self.state.texts());
            }
            return before;
        }
        let changed = first_changed(self.state.source_files(), &files).filter(|_| follow);
        self.set_files(files, focus);
        if let Some(index) = changed {
            self.state.goto_edit(index, self.rows);
        }
        true
    }

    /// Negative is up.
    pub fn scroll(&mut self, rows: i32) {
        let by = usize::try_from(rows.unsigned_abs()).unwrap_or(usize::MAX);
        let step = if rows < 0 {
            ob_gui_diff::Move::Up(by)
        } else {
            ob_gui_diff::Move::Down(by)
        };
        self.state.scroll(step, self.rows);
    }

    /// The scope asked for and not yet shown, which the next switch steps from.
    pub const fn expect_scope(&mut self, scope: Option<Scope>) {
        self.asked = scope;
    }

    /// Oldest first.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    #[must_use]
    pub const fn state(&self) -> &DiffState {
        &self.state
    }

    fn colour(&self, token: Token) -> gpui::Rgba {
        rgb(self.theme.color(token).hex())
    }

    fn number(&self, cell: &Cell, side: Side, gutter: Gutter<'_>) -> Div {
        let (number, tone, finding) = (cell.number, cell.tone, cell.finding);
        let noted = match side {
            Side::Old => gutter.old,
            Side::New => gutter.new,
        };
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
            .children(noted.then(|| {
                div()
                    .text_color(self.colour(Token::StatusAttention))
                    .child(COMMENT_GLYPH)
            }))
            .child(number.to_string());
        let on_pick = gutter
            .on_pick
            .filter(|_| !self.read_only || self.commenting);
        self.clickable(column, Pick::Comment(gutter.index, side), on_pick)
    }

    /// One of a word-diff row's two numbers; blank where the line is on the other side only.
    fn side_number(
        &self,
        number: Option<usize>,
        cell: &Cell,
        (side, gutter): (Side, Gutter<'_>),
    ) -> Div {
        number.map_or_else(
            || div().w(px(self.config.number_width)).flex_none(),
            |number| {
                let cell = Cell {
                    number,
                    tone: cell.tone,
                    segments: Vec::new(),
                    finding: cell.finding.filter(|_| side == Side::New),
                };
                self.number(&cell, side, gutter)
            },
        )
    }

    fn piece(&self, tone: Tone, segment: &Segment) -> Div {
        let piece = div().child(display(&segment.text));
        let piece = match segment.tone {
            Some(Tone::Removed) => piece.line_through(),
            _ => piece,
        };
        let tone = segment.tone.unwrap_or(tone);
        let piece = match text_token(tone, segment.token) {
            Some(token) => piece.text_color(self.colour(token)),
            None => piece,
        };
        let piece = piece.font_weight(weight(segment.changed));
        if underlined(segment.changed, &segment.text) {
            piece.underline()
        } else {
            piece
        }
    }

    /// The sign leads the first visual line; the rest are indented under it.
    fn visual_line(&self, tone: Tone, at: usize, segments: &[Segment]) -> Div {
        let lead = if at == 0 {
            sign(tone)
        } else {
            sign(Tone::Context)
        };
        div()
            .flex()
            .flex_row()
            .h(px(f32::from(self.config.row_height)))
            .child(
                div()
                    .text_color(self.colour(gutter_token(tone)))
                    .child(lead),
            )
            .children(segments.iter().map(|segment| self.piece(tone, segment)))
    }

    fn text(&self, cell: &Cell, columns: Option<usize>) -> Div {
        let lines = wrap_segments(&cell.segments, columns)
            .into_iter()
            .enumerate()
            .map(|(at, segments)| self.visual_line(cell.tone, at, &segments));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .children(lines)
    }

    /// Text that wraps where the state counted it.
    fn wrapped(&self, text: &str, columns: Option<usize>) -> Vec<Div> {
        let cuts: Vec<usize> = columns
            .into_iter()
            .flat_map(|columns| line_breaks(text, columns))
            .chain([text.len()])
            .collect();
        cuts.iter()
            .scan(0, |from, &to| {
                let line = text.get(*from..to).unwrap_or_default();
                *from = to;
                Some(
                    div()
                        .h(px(f32::from(self.config.row_height)))
                        .child(display(line)),
                )
            })
            .collect()
    }

    fn note_columns(&self) -> Option<usize> {
        self.state.columns().map(|columns| columns.note)
    }

    /// The text columns that fit `width` pixels of rows, in cells `advance` pixels wide.
    fn columns_for(&self, (width, advance): (f32, f32)) -> Columns {
        let inner = width - self.config.bar_width;
        let fit = |pixels: f32| whole_columns(pixels, advance);
        let code = |pixels: f32| {
            fit(pixels - self.config.number_width)
                .saturating_sub(SIGN_COLUMNS)
                .max(1)
        };
        Columns {
            line: code(inner),
            half: code(inner / 2.0),
            words: code(inner - self.config.number_width),
            note: fit(inner - f32::from(space::S8)),
        }
    }

    fn half(&self, cell: Option<&Cell>, at: (Side, Gutter<'_>)) -> Div {
        let side = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden();
        match cell {
            Some(cell) => side
                .child(self.number(cell, at.0, at.1))
                .child(self.text(cell, self.state.columns().map(|columns| columns.half))),
            None => side.bg(self.colour(Token::Deck)),
        }
    }

    fn hunk_header(&self, wide: Div, header: &str, folded: bool, index: Option<HunkIndex>) -> Div {
        wide.bg(self.colour(Token::Deck))
            .text_color(self.colour(Token::InkMuted))
            .child(display(&format!(
                "{} {header}",
                if folded { "+" } else { "-" }
            )))
            .children(
                index
                    .and_then(index_tag)
                    .map(|(tag, token)| div().pl_2().text_color(self.colour(token)).child(tag)),
            )
    }

    fn body(&self, view: &RowView, gutter: Gutter<'_>) -> Div {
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
                    .children(
                        gutter
                            .open
                            .map(|(on_pick, file)| self.open_button(file, on_pick)),
                    )
            }
            RowView::Outside => wide
                .pl(px(f32::from(space::S8)))
                .text_color(self.colour(Token::InkBright))
                .child(display("Findings outside this diff")),
            RowView::Note {
                flag,
                text,
                card: None,
                selected,
            } => self.picked(self.thread_row(wide, flag.token(), text), *selected),
            RowView::Note {
                card: Some(card), ..
            } => self.card_row(wide, card, gutter.on_pick),
            RowView::Detail { text, selected } => {
                self.picked(self.thread_row(wide, Token::Ink, text), *selected)
            }
            RowView::Thread {
                head,
                resolved,
                text,
            } => self.thread_row(
                wide,
                match (resolved, head) {
                    (true, _) => Token::InkMuted,
                    (false, true) => Token::StatusAttention,
                    (false, false) => Token::InkBright,
                },
                text,
            ),
            RowView::Hunk {
                header,
                folded,
                index,
            } => self.hunk_header(wide, header, *folded, *index),
            RowView::Gap { lines, why } => self.gap_row(wide, *lines, *why),
            RowView::Why { text } => self.thread_row(wide, Token::InkMuted, text),
            RowView::Item { status, text } => self.item_row(wide, *status, text),
            RowView::Risk { text } => self.thread_row(wide, Token::StatusAttention, text),
            RowView::Hidden { file: None } => wide
                .pl(px(f32::from(space::S8)))
                .text_color(self.colour(Token::InkBright))
                .child(display(&format!("Hidden ({})", self.state.hidden_count()))),
            RowView::Hidden { file: Some(file) } => self.hidden_row(wide, file),
            RowView::Line { old, new, cell } if self.state.mode() == Mode::Words => wide
                .child(self.side_number(*old, cell, (Side::Old, gutter)))
                .child(self.side_number(*new, cell, (Side::New, gutter)))
                .child(self.text(cell, self.state.columns().map(|columns| columns.words))),
            RowView::Line { cell, .. } => wide
                .child(self.number(cell, Side::New, gutter))
                .child(self.text(cell, self.state.columns().map(|columns| columns.line))),
            RowView::Split { left, right } => wide
                .child(self.half(left.as_ref(), (Side::Old, gutter)))
                .child(self.half(right.as_ref(), (Side::New, gutter))),
        }
    }

    fn gap_row(&self, wide: Div, lines: usize, why: Option<&str>) -> Div {
        wide.text_color(self.colour(Token::InkMuted))
            .child(display(&format!(
                "\u{22ef} {lines} hidden line{}{}{}",
                if lines == 1 { "" } else { "s" },
                why.map_or("", |_| " \u{b7} "),
                why.unwrap_or_default()
            )))
    }

    fn thread_row(&self, wide: Div, token: Token, text: &str) -> Div {
        wide.flex_col()
            .whitespace_nowrap()
            .pl(px(f32::from(space::S8)))
            .text_color(self.colour(token))
            .children(self.wrapped(text, self.note_columns()))
    }

    /// A finding's summary and detail, then the buttons that act on it.
    fn picked(&self, row: Div, selected: bool) -> Div {
        if selected {
            row.bg(self.colour(Token::Selected))
        } else {
            row
        }
    }

    fn card_row(&self, wide: Div, card: &Card, on_pick: Option<&OnPick>) -> Div {
        let buttons = card.actions().map(|(act, label)| {
            let button = div()
                .h(px(f32::from(self.config.row_height)))
                .px(px(f32::from(space::S8)))
                .border_1()
                .border_color(self.colour(Token::Line))
                .text_color(self.colour(Token::InkBright))
                .child(display(label));
            self.clickable(button, Pick::Card(card.id, act), on_pick)
        });
        let row = wide
            .pl(px(f32::from(space::S8)))
            .gap(px(f32::from(space::S8)))
            .children(buttons);
        self.picked(row, card.selected)
    }

    fn item_row(&self, wide: Div, status: ItemStatus, text: &str) -> Div {
        let token = match status {
            ItemStatus::Added => Token::StatusDone,
            ItemStatus::Removed => Token::StatusFailed,
            ItemStatus::Changed | ItemStatus::Renamed | ItemStatus::Moved | ItemStatus::Unknown => {
                Token::StatusAttention
            }
        };
        self.thread_row(wide, token, text)
    }

    fn hidden_row(&self, wide: Div, file: &HiddenFile) -> Div {
        let part = |token, text: &str| div().text_color(self.colour(token)).child(display(text));
        wide.whitespace_nowrap()
            .gap(px(f32::from(space::S8)))
            .pl(px(f32::from(space::S8)))
            .child(part(Token::InkMuted, if file.open { "-" } else { "+" }))
            .child(part(Token::Ink, &file.path))
            .child(part(Token::InkMuted, &file.why))
            .child(part(Token::StatusDone, &format!("+{}", file.added)))
            .child(part(
                Token::StatusFailed,
                &format!("\u{2212}{}", file.removed),
            ))
    }

    fn mark_colour(&self, mark: Mark) -> gpui::Rgba {
        match mark {
            Mark::None => self.colour(Token::Deck),
            Mark::Added => self.colour(Token::StatusDone),
            Mark::Removed => self.colour(Token::StatusFailed),
            Mark::Changed => self.colour(Token::StatusAttention),
        }
    }

    fn open_button(&self, file: FileKey, on_pick: &OnPick) -> Div {
        let button = div()
            .px(px(f32::from(space::S8)))
            .border_1()
            .border_color(self.colour(Token::Line))
            .text_color(self.colour(Token::InkBright))
            .child("Open");
        let pick = Pick::Open {
            file,
            line: None,
            target: OpenIn::Ide,
        };
        self.clickable(button, pick, Some(on_pick))
    }

    fn row(&self, view: &RowView, mark: Mark, gutter: Gutter<'_>) -> Div {
        let index = gutter.index;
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
            .h(px(
                f32::from(self.config.row_height) * lines_f32(self.state.lines(index))
            ))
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
            .child(self.body(view, gutter));
        if marked {
            row.bg(self.colour(Token::Selected))
        } else {
            row
        }
    }

    /// Reads the rows' width and the font's cell width, and draws again when either changed.
    fn measure(&self) -> impl gpui::IntoElement + use<> {
        let measured = Rc::clone(&self.measured);
        let painted = Rc::clone(&self.painted);
        let font = gpui::font(self.config.font_family.clone());
        let size = px(self.config.font_size);
        canvas(
            move |bounds, window, _| {
                let text = window.text_system();
                let Ok(cell) = text.advance(text.resolve_font(&font), size, 'm') else {
                    return;
                };
                let on_screen = bounds.intersect(&window.content_mask().bounds);
                painted.set(f32::from(on_screen.size.height));
                let now = Some((f32::from(bounds.size.width), f32::from(cell.width)));
                if measured.replace(now) != now {
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// Parses the files the rows asked for off the UI thread, and draws again as each lands.
    fn parse(&self) -> impl gpui::IntoElement + use<> {
        let mail = self.syntax.mail();
        canvas(
            move |_, window, cx| {
                for job in mail.take() {
                    off_thread(job, mail.clone(), window, cx);
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
    }

    fn minimap(&self, on_pick: Option<&OnPick>) -> Div {
        let marks = self.state.minimap(self.rows);
        let count = marks.len();
        let record = self.config.record;
        let buckets: Vec<Div> = marks
            .into_iter()
            .enumerate()
            .map(|(at, mark)| {
                let bucket = div().w_full().flex_1().bg(self.mark_colour(mark));
                let Some(on_pick) = on_pick.cloned() else {
                    return bucket;
                };
                // No hover fill: it would hide the mark under the pointer.
                bucket
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        record(DIFF_MINIMAP, window, cx);
                        on_pick(Pick::Minimap(at, count), window, cx);
                    })
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.config.minimap_width))
            .h_full()
            .children(buckets)
    }

    /// Hands the wheel over `element` to the host as `pick`.
    fn wheeled(&self, element: Div, pick: fn(f32) -> Pick, on_pick: Option<&OnPick>) -> Div {
        let Some(on_pick) = on_pick.cloned() else {
            return element;
        };
        let line = px(f32::from(self.config.row_height));
        element.on_scroll(move |event, window, cx| {
            cx.stop_propagation();
            let pixels = f32::from(event.delta.pixel_delta(line).y);
            on_pick(pick(pixels), window, cx);
        })
    }

    /// A row already filled, as the cursor's is, keeps its fill under the pointer.
    fn clickable(&self, mut row: Div, pick: Pick, on_pick: Option<&OnPick>) -> Div {
        let Some(on_pick) = on_pick.cloned() else {
            return row;
        };
        let selected = gpui::Fill::from(self.colour(Token::Selected));
        let filled = row.style().background == Some(selected);
        let hull = self.colour(Token::Hull);
        let (record, control) = (self.config.record, pick.control());
        row.cursor_pointer()
            .hover(move |style| if filled { style } else { style.bg(hull) })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                if let Some(control) = control {
                    record(control, window, cx);
                }
                on_pick(pick, window, cx);
            })
    }

    /// A line row of a commenting pane: a press starts on it, a drag or a shift press reaches it.
    fn selectable(&self, mut row: Div, at: usize, on_pick: Option<&OnPick>) -> Div {
        let Some(on_pick) = on_pick.cloned() else {
            return row;
        };
        let selected = gpui::Fill::from(self.colour(Token::Selected));
        let filled = row.style().background == Some(selected);
        let hull = self.colour(Token::Hull);
        let record = self.config.record;
        let (moved, released) = (Rc::clone(&on_pick), Rc::clone(&on_pick));
        row.cursor_pointer()
            .hover(move |style| if filled { style } else { style.bg(hull) })
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                let pick = if event.modifiers.shift {
                    Pick::Extend(at)
                } else {
                    Pick::Line(at)
                };
                if let Some(control) = pick.control() {
                    record(control, window, cx);
                }
                on_pick(pick, window, cx);
            })
            .on_mouse_move(move |event, window, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    moved(Pick::Drag(at), window, cx);
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                released(Pick::Release(at), window, cx);
            })
    }

    fn line(&self) -> Div {
        div()
            .flex()
            .flex_row()
            .flex_none()
            .w_full()
            .gap(px(f32::from(space::S8)))
            .px(px(f32::from(space::S8)))
            .h(px(f32::from(self.config.row_height)))
            .overflow_hidden()
            .whitespace_nowrap()
    }

    fn part(&self, token: Token, text: &str) -> Div {
        div().text_color(self.colour(token)).child(display(text))
    }

    fn bar(&self, on_pick: Option<&OnPick>) -> Option<Div> {
        if self.state.repos().is_empty() {
            return None;
        }
        let (place, failure) = bar_text(
            self.state.repos(),
            self.state.current_file(),
            self.state.files().len(),
        );
        let place = if self.state.caught_up() && self.state.current_file().is_none() {
            "Nothing changed since your last view".to_owned()
        } else {
            place
        };
        let row = self
            .line()
            .child(self.part(Token::InkBright, &place))
            .children(failure.map(|failure| self.part(Token::StatusFailed, &failure)));
        Some(self.clickable(row, Pick::List, on_pick))
    }

    fn list_line(&self, row: &ListRow) -> Div {
        match row {
            ListRow::Repo {
                name,
                files,
                error,
                head,
            } => {
                let line = head_parts(name, head.as_ref())
                    .into_iter()
                    .fold(self.line(), |line, (token, text)| {
                        line.child(self.part(token, &text))
                    });
                match error {
                    Some(error) => line.child(self.part(Token::StatusFailed, error)),
                    None if *files == 0 => line.child(self.part(Token::InkMuted, "No changes")),
                    None => line.child(self.part(Token::InkMuted, &format!("{files} files"))),
                }
            }
            ListRow::File {
                status,
                path,
                added,
                removed,
                ..
            } => self
                .line()
                .child(self.part(status_token(*status), &format!("  {status}")))
                .child(self.part(Token::Ink, path))
                .child(self.part(Token::StatusDone, &format!("+{added}")))
                .child(self.part(Token::StatusFailed, &format!("\u{2212}{removed}"))),
        }
    }

    #[must_use]
    pub fn file_column(&self, on_pick: &OnPick) -> AnyElement {
        let rows = self.state.listed();
        let current = self.state.current_file();
        let lines = rows
            .iter()
            .skip(self.column_first())
            .take(self.column_rows())
            .map(|row| self.column_line(row, current, on_pick));
        let column = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_family(self.config.font_family.clone())
            .text_size(px(self.config.font_size))
            .line_height(px(f32::from(self.config.row_height)))
            .text_color(self.colour(Token::Ink))
            .children(lines);
        self.wheeled(column, Pick::ColumnWheel, Some(on_pick))
            .into_any_element()
    }

    fn column_line(&self, row: &ListRow, current: Option<usize>, on_pick: &OnPick) -> Div {
        let line = self.list_line(row);
        let ListRow::File { file, .. } = row else {
            return line;
        };
        let line = if Some(*file) == current {
            line.bg(self.colour(Token::Selected))
        } else {
            line
        };
        self.clickable(line, Pick::File(*file), Some(on_pick))
    }

    fn list_body(&self, at: usize, on_pick: Option<&OnPick>) -> Div {
        let top = at.saturating_add(1).saturating_sub(self.rows);
        let rows: Vec<Div> = self
            .list()
            .iter()
            .enumerate()
            .skip(top)
            .take(self.rows)
            .map(|(index, row)| {
                let line = self.list_line(row);
                let line = if index == at {
                    line.bg(self.colour(Token::Selected))
                } else {
                    line
                };
                self.clickable(line, Pick::Row(index), on_pick)
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .overflow_hidden()
            .children(rows)
    }

    fn diff_body(&mut self, on_pick: Option<&OnPick>, menu: Option<&RowMenu>) -> Div {
        let top = self.state.top();
        let marks = self.state.gutter_marks(self.rows);
        let mode = self.state.mode();
        let views: Vec<(RowView, Mark)> = self
            .state
            .visible(self.rows)
            .iter()
            .zip(marks)
            .filter_map(|(row, mark)| {
                let view = match *row {
                    Row::Hidden { file } => hidden_view(&self.state, file),
                    Row::Why { file } => why_view(&self.state, file),
                    Row::Risk { risk, .. } => risk_view(&self.state, risk),
                    Row::Item { file, item } => item_view(&self.state, file, item),
                    Row::Thread { thread, part, .. } => thread_view(&self.state, thread, part),
                    Row::Hunk { .. }
                    | Row::File { .. }
                    | Row::Note { .. }
                    | Row::Loose { .. }
                    | Row::Context { .. }
                    | Row::Removed { .. }
                    | Row::Added { .. }
                    | Row::Pair { .. } => row_view(
                        self.state.files(),
                        self.state.findings(),
                        row,
                        (self.state.layout(), mode, self.state.highlight()),
                        (&mut self.cache, &mut self.syntax),
                    )
                    .map(|view| annotated(&self.state, row, view)),
                    Row::Gap { id, from, lines } => Some(RowView::Gap {
                        lines,
                        why: self.state.gap_reason(id, from, lines),
                    }),
                };
                Some((view?, mark))
            })
            .collect();
        let noted: Vec<(usize, Side)> = self
            .state
            .comment_rows()
            .iter()
            .filter_map(|&(row, at)| Some((row, self.state.comments().items().get(at)?.side)))
            .collect();
        let rows: Vec<AnyElement> = views
            .iter()
            .enumerate()
            .map(|(offset, (view, mark))| {
                let index = top.saturating_add(offset);
                let split = two_sided(view, self.state.mode());
                let has = |side| noted.contains(&(index, side));
                let gutter = Gutter {
                    index,
                    old: has(Side::Old),
                    new: has(Side::New) || (!split && has(Side::Old)),
                    on_pick: on_pick.filter(|_| !self.read_only || self.commenting),
                    open: menu
                        .and(on_pick)
                        .zip(self.row_target(index).map(|target| target.file)),
                };
                let row = self.row(view, *mark, gutter);
                let row = match row_pick(view, index) {
                    Some(Pick::Line(at)) if self.commenting => self.selectable(row, at, on_pick),
                    Some(pick) => self.clickable(row, pick, on_pick),
                    None => row,
                };
                self.with_menu(row.into_any_element(), index, menu)
            })
            .collect();
        let all_hidden = self.state.layout().is_empty() && !self.state.files().is_empty();
        let rows = if all_hidden {
            vec![
                div()
                    .px(px(f32::from(space::S8)))
                    .text_color(self.colour(Token::InkMuted))
                    .child("Every change is hidden")
                    .into_any_element(),
            ]
        } else {
            rows
        };
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_hidden()
                    .relative()
                    .children(rows)
                    .child(self.measure()),
            )
            .child(self.minimap(on_pick))
    }

    fn with_menu(&self, row: AnyElement, index: usize, menu: Option<&RowMenu>) -> AnyElement {
        match menu.zip(self.row_target(index)) {
            Some((menu, target)) => menu(target, row),
            None => row,
        }
    }

    fn frame(&self) -> Vec<Framed> {
        let top = self.state.top();
        let height = f32::from(self.config.row_height);

        self.state
            .visible(self.rows)
            .iter()
            .enumerate()
            .scan(0.0_f32, |bottom, (offset, row)| {
                let lines = self.state.lines(top.saturating_add(offset));
                *bottom = height.mul_add(lines_f32(lines), *bottom);
                Some(Framed {
                    bottom: *bottom,
                    lines: framed_lines(row),
                })
            })
            .collect()
    }

    fn draw(&mut self, on_pick: Option<&OnPick>, menu: Option<&RowMenu>) -> AnyElement {
        self.fit_rows();
        let columns = self.measured.get().map(|size| self.columns_for(size));
        self.state.set_columns(columns, self.rows);
        self.drop_stale_column();
        let strip: Vec<Div> = self
            .strip()
            .into_iter()
            .map(|line| {
                let row = self.line().child(self.part(line.token, &line.text));
                match line.pick {
                    Some(pick) => self.clickable(row, pick, on_pick),
                    None => row,
                }
            })
            .collect();
        let listing = self.listing();
        self.framed = if listing.is_none() {
            self.frame()
        } else {
            Vec::new()
        };
        let body = match listing {
            Some(at) => self.list_body(at, on_pick),
            None => self.diff_body(on_pick, menu),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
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
            .children(self.bar(on_pick))
            .child(self.wheeled(
                div().flex().flex_1().min_h(px(0.0)).child(body),
                Pick::Wheel,
                on_pick,
            ))
            .children(strip)
            .child(self.parse())
            .into_any_element()
    }

    /// Off a thread the reply key reloads, where there is a worktree to reread.
    fn reply_or_reload(&self, command: Command) -> Command {
        if command == Command::Reply && !self.read_only && !self.state.on_thread() {
            Command::Reload
        } else {
            command
        }
    }

    /// False where there is nothing for the command to act on.
    fn applies(&self, command: Command) -> bool {
        let opens = command != Command::OpenHidden
            || self.state.on_hidden_file()
            || self.state.on_thread()
            || self.state.on_item()
            || self.state.on_gap();
        let views = !matches!(command, Command::Viewed | Command::SinceView);
        opens && (views || self.state.keeps_viewed())
    }

    /// A comment on the pending review, or a command on a thread; `None` runs as any command does.
    fn run_annotation(&mut self, command: Command) -> Option<KeyOutcome> {
        if let Command::Comment(side) = command {
            return self.commenting.then(|| {
                comment_box::open_box_here(self, Some(side).filter(|side| *side == Side::Old));
                KeyOutcome::Consumed
            });
        }
        if !matches!(command, Command::Reply | Command::ResolveThread) {
            return None;
        }
        if !self.state.on_thread() {
            return Some(KeyOutcome::Ignored);
        }
        if !comment_box::ask_pending(self, command) {
            self.ask_thread(command);
        }
        Some(KeyOutcome::Consumed)
    }

    /// What a command does, whether a key or a click asked for it.
    fn run(&mut self, command: Command) -> KeyOutcome {
        if command == Command::Files {
            self.open_list();
            return KeyOutcome::Consumed;
        }
        let command = self.reply_or_reload(command);
        if let Some(outcome) = self.run_annotation(command) {
            return outcome;
        }
        if !self.applies(command) {
            return KeyOutcome::Ignored;
        }
        self.drop_stale_column();
        self.forget_missed();
        self.refused = self.refusal(command);
        if self.refused.is_some() {
            return KeyOutcome::Consumed;
        }
        let asked = self.asked_of_shell(command);
        if let Some(effect) = asked {
            self.effects.push(effect);
            return KeyOutcome::Consumed;
        }
        if let Some(older) = edit_step(command) {
            self.step_edit(older);
            return KeyOutcome::Consumed;
        }
        if command == Command::Send {
            self.send();
            return KeyOutcome::Consumed;
        }
        if let Command::Comment(side) = command {
            self.draft = self.state.draft_comment(side);
            self.keep_in_view();
            return KeyOutcome::Consumed;
        }
        let effect = apply(&mut self.state, command, self.rows);
        self.keep_in_view();
        self.refused = unmarked(command, &effect);
        if effect == Effect::Follow {
            self.follow = !self.follow;
            if !self.writing() {
                self.goto_latest();
            }
        }
        if effect != Effect::None {
            self.effects.push(effect);
        }
        KeyOutcome::Consumed
    }
}

/// Why a press to mark something viewed marked nothing.
fn unmarked(command: Command, effect: &Effect) -> Option<&'static str> {
    (command == Command::Viewed && *effect == Effect::None)
        .then_some("Nothing here can be marked viewed: a binary change is not in the diff")
}

fn off_thread(job: Job, mail: Mail, window: &Window, cx: &App) {
    let view = window.current_view();
    let parsed = cx.background_executor().spawn(async move { job.run() });
    window
        .spawn(cx, async move |cx| {
            mail.land(parsed.await);
            cx.update(|_, cx| cx.notify(view))
        })
        .detach();
}

/// What a click on a whole row of the diff picks.
const fn row_pick(view: &RowView, index: usize) -> Option<Pick> {
    match view {
        RowView::Hidden { .. } => Some(Pick::Hidden(index)),
        RowView::Item { .. } => Some(Pick::Item(index)),
        RowView::Gap { .. } => Some(Pick::Gap(index)),
        RowView::Thread { head: true, .. } => Some(Pick::Thread(index)),
        RowView::Hunk { .. } => Some(Pick::Hunk(index)),
        RowView::File { .. }
        | RowView::Thread { .. }
        | RowView::Line { .. }
        | RowView::Split { .. } => Some(Pick::Line(index)),
        RowView::Outside
        | RowView::Note { .. }
        | RowView::Detail { .. }
        | RowView::Why { .. }
        | RowView::Risk { .. } => None,
    }
}

impl Pane<AnyElement> for DiffPane {
    fn title(&self) -> String {
        format!("Diff ({} files)", self.state.files().len())
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        if self.writing() {
            return self.draft_key(key);
        }
        if let Some(at) = self.listing() {
            return self.list_key(at, key);
        }
        let Some(command) = command(key).filter(|asked| {
            !self.read_only
                || !asked.needs_worktree()
                || self.commenting && matches!(asked, Command::Comment(_))
        }) else {
            return KeyOutcome::Ignored;
        };
        self.run(command)
    }

    fn resized(&mut self, size: Size) {
        self.fit = rows_that_fit(size.height, self.config.row_height);
        self.fit_rows();
    }

    fn view(&mut self) -> AnyElement {
        self.draw(None, None)
    }
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::{BlockNote, FileIndex, FileNote, HideReason, HunkNote, Span};
    use pretty_assertions::assert_eq;

    use super::*;
    use ob_proto::gui::Risk;

    fn press(pane: &mut DiffPane, name: &str, modifiers: ob_gui_api::Modifiers) -> Vec<Effect> {
        pane.key(&Key {
            name: name.to_owned(),
            modifiers,
        });
        pane.take_effects()
    }

    fn threaded() -> DiffPane {
        let text = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n";
        let mut pane = DiffPane::new(
            ob_diff::parse_diff(text).expect("diff"),
            Theme::darcula(),
            DiffConfig::default(),
        )
        .read_only();
        let thread = ob_proto::gui::PrThread {
            id: "T1".to_owned(),
            path: "a.rs".to_owned(),
            line: Some(1),
            start_line: None,
            old: false,
            resolved: false,
            outdated: false,
            comments: Vec::new(),
        };
        let item = ob_gui_diff::Thread {
            repo: "acme/api#1".to_owned(),
            thread,
        };
        pane.set_threads(Threads::new(vec![item], vec!["acme/api#1".to_owned()]));
        pane
    }

    #[test]
    fn an_open_pick_reaches_the_shell_and_a_deleted_file_has_nothing_to_open() {
        let text = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n\
                    diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n\
                    @@ -1 +0,0 @@\n-a\n";
        let mut pane = DiffPane::new(
            ob_diff::parse_diff(text).expect("diff"),
            Theme::darcula(),
            DiffConfig::default(),
        )
        .read_only();

        let picked = pane.file_key(0).expect("a file");
        let mut files = pane.state().files().to_vec();
        files.insert(0, file("0.rs", "x"));
        pane.refresh(files, Vec::new());

        pane.pick(Pick::Open {
            file: picked,
            line: Some(1),
            target: OpenIn::Ide,
        });

        assert_eq!(
            pane.take_effects(),
            [Effect::Edit {
                file: 1,
                line: Some(1),
                target: OpenIn::Ide,
            }]
        );
        assert_eq!(
            (pane.location(1), pane.location(2)),
            (Some(("", "a.rs")), None)
        );
    }

    #[test]
    fn code_outside_the_diff_is_said_until_the_next_key() {
        let mut pane = DiffPane::new(
            vec![file("a.rs", "x")],
            Theme::darcula(),
            DiffConfig::default(),
        );
        let held = pane.show_code(&CodeRef {
            repo: String::new(),
            pr: None,
            path: "gone.rs".to_owned(),
            old: false,
            lines: None,
        });
        let said = pane.missed().map(str::to_owned);
        press(&mut pane, "j", ob_gui_api::Modifiers::NONE);

        assert_eq!(
            (held, said.as_deref(), pane.missed()),
            (false, Some("gone.rs is outside this diff"), None)
        );
    }

    #[test]
    fn a_thread_takes_a_reply_and_a_resolve_that_only_ask() {
        use ob_gui_api::Modifiers;

        let mut pane = threaded();
        let press = |pane: &mut DiffPane, name: &str, modifiers| {
            pane.key(&Key {
                name: name.to_owned(),
                modifiers,
            })
        };
        while !pane.state().on_thread() {
            press(&mut pane, "j", Modifiers::NONE);
        }

        press(&mut pane, "r", Modifiers::NONE);
        typed(&mut pane, "ok");
        press(&mut pane, "enter", Modifiers::NONE);
        press(&mut pane, "s", Modifiers::SHIFT);

        assert_eq!(
            pane.take_effects(),
            [
                Effect::ThreadReply {
                    thread: "T1".to_owned(),
                    about: "acme/api#1 a.rs".to_owned(),
                    body: "ok".to_owned(),
                },
                Effect::ThreadResolve {
                    thread: "T1".to_owned(),
                    about: "acme/api#1 a.rs".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn the_reply_key_off_a_thread_reloads_a_worktree_diff_only() {
        use ob_gui_api::Modifiers;

        let mut read_only = threaded();
        let mut worktree = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());

        assert_eq!(press(&mut read_only, "r", Modifiers::NONE), []);
        assert_eq!(press(&mut worktree, "r", Modifiers::NONE), [Effect::Reload]);
    }

    #[test]
    fn a_thread_is_replied_to_and_resolved_by_picking_its_lines() {
        let mut pane = threaded();
        while !pane.state().on_thread() {
            press(&mut pane, "j", ob_gui_api::Modifiers::NONE);
        }
        let offered: Vec<String> = pane.strip().into_iter().map(|line| line.text).collect();

        pane.pick(Pick::Command(Command::Reply));
        typed(&mut pane, "ok");
        press(&mut pane, "enter", ob_gui_api::Modifiers::NONE);
        pane.pick(Pick::Command(Command::ResolveThread));

        assert_eq!(offered, ["Reply to this thread", "Resolve this thread"]);
        // The pane is read only and its reply was taken by the press above.
        assert_eq!(
            pane.take_effects(),
            [Effect::ThreadResolve {
                thread: "T1".to_owned(),
                about: "acme/api#1 a.rs".to_owned(),
            }]
        );
    }

    #[test]
    fn a_picked_line_takes_the_cursor_and_a_picked_hunk_header_folds() {
        let mut pane = threaded();
        pane.pick(Pick::Line(2));
        let cursor = pane.state().cursor();
        let header = pane
            .state()
            .layout()
            .window(0, pane.state().layout().len())
            .iter()
            .position(|row| matches!(row, Row::Hunk { .. }))
            .expect("a hunk");
        let open = pane.state().layout().len();

        pane.pick(Pick::Hunk(header));

        assert_eq!(cursor, 2);
        assert!(pane.state().layout().len() < open);
    }

    fn commenting() -> DiffPane {
        let text =
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-a\n-b\n+c\n+d\n";
        let files = ob_diff::parse_diff(text).expect("diff");
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default())
            .read_only()
            .commenting();
        let head = ob_gui_diff::PrHead {
            order: Some(1),
            number: 3,
            ci: None,
        };
        pane.set_repos(vec![RepoSection {
            head: Some(head),
            ..section("o/r", None, 1)
        }]);
        pane.pick(Pick::Command(Command::Layout(Mode::Inline)));
        pane.take_effects();
        pane
    }

    fn row_of(pane: &DiffPane, text: &str) -> usize {
        let mut state = pane.state().clone();
        (0..state.layout().len())
            .find(|at| {
                state.pick_row(*at, 100);
                state.selected_text() == text
            })
            .expect("the line")
    }

    #[test]
    fn a_range_from_a_removed_line_to_an_added_one_keeps_both_sides() {
        let mut pane = commenting();
        let (first, last) = (row_of(&pane, "-a\n"), row_of(&pane, "+d\n"));

        pane.pick(Pick::Line(first));
        pane.pick(Pick::Drag(last));
        pane.pick(Pick::Release(last));
        typed(&mut pane, "why");
        pane.write("enter", None);

        let save = Effect::PendingSave {
            about: "o/r#3".to_owned(),
            path: "a.rs".to_owned(),
            line: 2,
            start: Some(1),
            start_left: true,
            left: false,
            id: None,
            body: "why".to_owned(),
        };
        assert_eq!(pane.take_effects(), [save]);
    }

    #[test]
    fn a_dragged_range_of_lines_takes_a_comment_that_a_refused_save_keeps() {
        let mut pane = commenting();
        let (first, last) = (row_of(&pane, "+c\n"), row_of(&pane, "+d\n"));

        pane.pick(Pick::Line(first));
        pane.pick(Pick::Drag(last));
        pane.pick(Pick::Release(last));
        typed(&mut pane, "why");
        pane.write("enter", None);
        let asked = pane.take_effects();
        pane.saved(false);
        pane.pick(Pick::SaveDraft);
        let retried = pane.take_effects();
        pane.saved(true);

        let save = Effect::PendingSave {
            about: "o/r#3".to_owned(),
            path: "a.rs".to_owned(),
            line: 2,
            start: Some(1),
            start_left: false,
            left: false,
            id: None,
            body: "why".to_owned(),
        };
        assert_eq!((asked, retried), (vec![save.clone()], vec![save]));
        assert!(!pane.writing());
    }

    #[test]
    fn a_pending_draft_is_edited_discarded_and_submitted() {
        let mut pane = commenting();
        let draft = ob_proto::gui::PrThreadComment {
            author: "me".to_owned(),
            bot: false,
            at: String::new(),
            id: "C1".to_owned(),
            body: "old".to_owned(),
            pending: true,
        };
        let thread = ob_proto::gui::PrThread {
            id: "T1".to_owned(),
            path: "a.rs".to_owned(),
            line: Some(1),
            start_line: None,
            old: false,
            resolved: false,
            outdated: false,
            comments: vec![draft],
        };
        let item = ob_gui_diff::Thread {
            repo: "o/r#3".to_owned(),
            thread,
        };
        pane.set_threads(Threads::new(vec![item], vec!["o/r#3".to_owned()]));
        while !pane.state().on_thread() {
            press(&mut pane, "j", ob_gui_api::Modifiers::NONE);
        }

        pane.pick(Pick::Command(Command::Reply));
        typed(&mut pane, "er");
        pane.write("enter", None);
        pane.saved(true);
        pane.pick(Pick::Command(Command::ResolveThread));
        pane.pick(Pick::Submit(Event::Approve));

        let about = || "o/r#3".to_owned();
        assert_eq!(
            pane.take_effects(),
            [
                Effect::PendingSave {
                    about: about(),
                    path: "a.rs".to_owned(),
                    line: 1,
                    start: None,
                    start_left: false,
                    left: false,
                    id: Some("C1".to_owned()),
                    body: "older".to_owned(),
                },
                Effect::PendingDiscard {
                    about: about(),
                    id: "C1".to_owned(),
                },
                Effect::PendingSubmit {
                    about: about(),
                    event: Event::Approve,
                    count: 1,
                },
            ]
        );
    }

    #[test]
    fn a_reply_is_kept_until_it_is_posted() {
        let mut pane = threaded();
        let none = ob_gui_api::Modifiers::NONE;
        while !pane.state().on_thread() {
            press(&mut pane, "j", none);
        }
        press(&mut pane, "r", none);
        typed(&mut pane, "ok");
        pane.write("enter", None);
        pane.take_effects();

        press(&mut pane, "r", none);
        pane.write("enter", None);
        let kept = pane.take_effects().len();
        pane.replied("T1");
        press(&mut pane, "r", none);
        pane.write("enter", None);

        assert_eq!((kept, pane.take_effects().len()), (1, 0));
    }

    #[test]
    fn a_read_only_diff_takes_no_comment_patch_or_scope_key() {
        let files = vec![file("a.rs", "one")];
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default()).read_only();
        let none = ob_gui_api::Modifiers::NONE;
        press(&mut pane, "n", none);
        let asked: Vec<Effect> = ["s", "t", "i"]
            .iter()
            .flat_map(|name| press(&mut pane, name, none))
            .collect();
        pane.pick(Pick::Comment(1, Side::New));

        assert_eq!((asked, pane.writing()), (Vec::new(), false));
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
                (Vec::new(), Some("Switch to uncommitted to stage or revert")),
                vec![Effect::Scope(Scope::Uncommitted)],
                true
            )
        );
    }

    #[test]
    fn a_patch_key_with_no_patch_says_why() {
        let diff = "diff --git a/i.png b/i.png
index 1..2 100644
Binary files a/i.png and b/i.png differ
";
        let files = ob_diff::parse_diff(diff).unwrap_or_default();
        let mut pane = DiffPane::new(files.clone(), Theme::darcula(), DiffConfig::default());
        pane.show(Scope::Uncommitted, files, Vec::new());

        let effects = press(&mut pane, "s", ob_gui_api::Modifiers::NONE);

        assert_eq!(
            (effects, pane.refused()),
            (Vec::new(), Some("A binary file cannot be patched by hunk"))
        );
    }

    fn typed(pane: &mut DiffPane, body: &str) {
        for ch in body.chars() {
            pane.write(&ch.to_string(), Some(&ch.to_string()));
        }
    }

    fn texts(pane: &DiffPane) -> Vec<String> {
        pane.strip().into_iter().map(|line| line.text).collect()
    }

    #[test]
    fn following_waits_for_an_open_comment_before_it_moves() {
        let none = ob_gui_api::Modifiers::NONE;
        let trail = || Trail {
            seq: Some(1),
            latest: Some(1),
            recent: vec![1],
        };
        let files = vec![file("a.rs", "one"), file("b.rs", "two")];
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
        for key in ["f", "n", "j", "i"] {
            press(&mut pane, key, none);
        }
        let drafting = (pane.set_trail(trail()), pane.state().current_file());
        press(&mut pane, "escape", none);
        let after = (pane.set_trail(trail()), pane.state().current_file());

        assert_eq!((drafting, after), ((false, Some(0)), (true, Some(1))));
    }

    #[test]
    fn a_click_that_leaves_a_draft_saves_it() {
        let none = ob_gui_api::Modifiers::NONE;
        for pick in [Pick::List, Pick::Comment(1, Side::New)] {
            let files = vec![file("a.rs", "one")];
            let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
            press(&mut pane, "n", none);
            press(&mut pane, "j", none);
            press(&mut pane, "i", none);
            typed(&mut pane, "keep");
            pane.pick(pick);

            let saved: Vec<&str> = pane
                .state()
                .comments()
                .items()
                .iter()
                .map(|item| item.body.as_str())
                .collect();
            assert_eq!(saved, vec!["keep"]);
        }
    }

    #[test]
    fn outdated_comments_are_removed_only_in_the_branch_scope() {
        let none = ob_gui_api::Modifiers::NONE;
        let files = vec![file("a.rs", "one")];
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
        press(&mut pane, "n", none);
        press(&mut pane, "j", none);
        let clean = pane.has_drafts();
        press(&mut pane, "i", none);
        typed(&mut pane, "why");
        press(&mut pane, "enter", none);
        assert_eq!((clean, pane.has_drafts()), (false, true));
        press(&mut pane, "t", none);
        pane.show(Scope::Uncommitted, vec![file("b.rs", "two")], Vec::new());
        press(&mut pane, "X", ob_gui_api::Modifiers::SHIFT);

        assert_eq!(pane.state().comments().items().len(), 1);
    }

    #[test]
    fn a_comment_is_typed_edited_sent_and_cleared() {
        let none = ob_gui_api::Modifiers::NONE;
        let ctrl = ob_gui_api::Modifiers::CTRL;
        let files = vec![file("a.rs", "one")];
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
        press(&mut pane, "n", none);
        press(&mut pane, "j", none);
        press(&mut pane, "i", none);
        typed(&mut pane, "no");
        press(&mut pane, "enter", none);
        press(&mut pane, "i", none);
        typed(&mut pane, "w");
        let editing = texts(&pane);
        press(&mut pane, "enter", none);
        press(&mut pane, "i", none);
        typed(&mut pane, "!");
        let sent = press(&mut pane, "enter", ctrl);
        pane.sent(true);

        assert_eq!(
            editing,
            vec![
                "Comment on a.rs line 1".to_owned(),
                "> now_".to_owned(),
                "1 comment".to_owned(),
            ]
        );
        assert_eq!(
            sent,
            vec![Effect::Send {
                text: "The user's comments on the diff. (1) a.rs line 1 [one]: now!".to_owned(),
                notes: r#"[{"repo":"","file":"a.rs","line":1,"note":"now!"}]"#.to_owned(),
            }]
        );
        assert_eq!(
            (texts(&pane), press(&mut pane, "enter", ctrl)),
            (Vec::new(), Vec::new())
        );
    }

    #[test]
    fn a_key_the_index_rules_out_says_why_and_a_partly_staged_hunk_takes_both() {
        let files = ob_diff::parse_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n",
        )
        .unwrap_or_default();
        let span = vec![Span { start: 1, len: 1 }];
        let held = |staged: &[Span], unstaged: &[Span]| {
            vec![FileIndex {
                path: "a.rs".to_owned(),
                staged: staged.to_vec(),
                unstaged: unstaged.to_vec(),
            }]
        };
        let tried = |index: Vec<FileIndex>| {
            let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
            pane.show(Scope::Uncommitted, files.clone(), Vec::new());
            pane.set_repos(vec![RepoSection {
                index: Some(index),
                ..section("r", None, 1)
            }]);
            press(&mut pane, "n", ob_gui_api::Modifiers::NONE);
            ["s", "u"].map(|key| {
                let posted = !press(&mut pane, key, ob_gui_api::Modifiers::NONE).is_empty();
                (posted, pane.refused())
            })
        };

        assert_eq!(
            [
                tried(held(&span, &[])),
                tried(held(&[], &[])),
                tried(held(&span, &span))
            ],
            [
                [(false, Some("This hunk is already staged")), (true, None)],
                [
                    (true, None),
                    (false, Some("Nothing in this hunk is staged"))
                ],
                [(true, None), (true, None)],
            ]
        );
    }

    #[test]
    fn a_hunk_with_hidden_lines_is_not_reverted() {
        let files = ob_diff::parse_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n-use a;\n+use b;\n one\n-two\n+three\n",
        )
        .unwrap_or_default();
        let block = |reason| BlockNote {
            reason,
            note: None,
            key: None,
            judged: None,
        };
        let focus = vec![Some(FileFocus {
            note: FileNote {
                path: "a.rs".to_owned(),
                hidden: false,
                reason: None,
                same_as: None,
                items: Vec::new(),
                text: Vec::new(),
                source: None,
                hunks: vec![HunkNote {
                    blocks: vec![block(Some(HideReason::Imports)), block(None)],
                    item: None,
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
    fn a_risk_and_a_hidden_reason_draw_their_sentences() {
        let lock = FileFocus {
            note: FileNote {
                path: "Cargo.lock".to_owned(),
                hidden: true,
                reason: Some(HideReason::Generated),
                same_as: None,
                items: Vec::new(),
                text: Vec::new(),
                source: None,
                hunks: Vec::new(),
            },
            context: 1,
            relaxed_context: 3,
        };
        let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
        pane.refresh(
            vec![file("a.rs", "one"), file("Cargo.lock", "two")],
            vec![None, Some(lock)],
        );
        pane.set_risks(Risks::new(vec![Risk {
            repo: String::new(),
            file: "a.rs".to_owned(),
            lines: Some((1, 4)),
            why: "drops\na lock".to_owned(),
        }]));

        assert_eq!(
            (why_view(pane.state(), 1), risk_view(pane.state(), 0)),
            (
                Some(RowView::Why {
                    text: "Generated file: review its source instead".to_owned()
                }),
                Some(RowView::Risk {
                    text: "\u{25b2} L1\u{2013}4 risk: drops a lock".to_owned()
                })
            )
        );
    }

    #[test]
    fn a_hidden_file_is_listed_with_its_reason_and_opens_on_enter_or_a_click() {
        let files = vec![file("a.rs", "one"), file("Cargo.lock", "two")];
        let hidden = FileFocus {
            note: FileNote {
                path: "Cargo.lock".to_owned(),
                hidden: true,
                reason: Some(HideReason::Generated),
                same_as: None,
                items: Vec::new(),
                text: Vec::new(),
                source: None,
                hunks: Vec::new(),
            },
            context: 1,
            relaxed_context: 3,
        };
        let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
        pane.refresh(files, vec![None, Some(hidden)]);
        let row = pane.state().layout().len().saturating_sub(1);
        let why = match hidden_view(pane.state(), Some(1)) {
            Some(RowView::Hidden { file: Some(file) }) => (file.path, file.why),
            _ => (String::new(), String::new()),
        };

        pane.pick(Pick::Hidden(row));
        let clicked = pane.state().is_open(1);
        key(&mut pane, "g");
        pane.goto_file(1);
        let kept = pane.state().is_open(1);
        key(&mut pane, "G");
        let end = pane.state().layout().len().saturating_sub(1);
        pane.pick(Pick::Hidden(end));
        key(&mut pane, "enter");

        assert_eq!(
            (why, clicked, kept, pane.state().is_open(1)),
            (
                ("Cargo.lock".to_owned(), "generated".to_owned()),
                true,
                true,
                true
            )
        );
    }

    #[test]
    fn enter_is_left_to_the_shell_off_a_hidden_row_and_a_reload_keeps_the_hidden_row() {
        let hidden = FileFocus {
            note: FileNote {
                path: "b.rs".to_owned(),
                hidden: true,
                reason: Some(HideReason::Docs),
                same_as: None,
                items: Vec::new(),
                text: Vec::new(),
                source: None,
                hunks: Vec::new(),
            },
            context: 1,
            relaxed_context: 3,
        };
        let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
        pane.refresh(
            vec![file("a.rs", "one"), file("b.rs", "two")],
            vec![None, Some(hidden.clone())],
        );
        let off = key(&mut pane, "enter");

        pane.state.pick_row(usize::MAX, 20);
        pane.refresh(
            vec![file("a.rs", "changed"), file("b.rs", "two")],
            vec![None, Some(hidden)],
        );

        assert_eq!(
            (off, pane.state().on_hidden_file()),
            (KeyOutcome::Ignored, true)
        );
    }

    #[test]
    fn going_to_a_hidden_file_opens_it_and_leaves_the_view_focused() {
        let files = vec![file("a.rs", "one"), file("b.rs", "two")];
        let hidden = FileFocus {
            note: FileNote {
                path: "b.rs".to_owned(),
                hidden: true,
                reason: Some(HideReason::Docs),
                same_as: None,
                items: Vec::new(),
                text: Vec::new(),
                source: None,
                hunks: Vec::new(),
            },
            context: 1,
            relaxed_context: 3,
        };
        let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
        pane.refresh(files, vec![None, Some(hidden)]);

        pane.goto_file(1);

        assert_eq!(
            (pane.state().current_file(), pane.state().everything()),
            (Some(1), false)
        );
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
    fn a_scope_switch_steps_on_from_one_still_being_read() {
        let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
        pane.expect_scope(Some(Scope::Uncommitted));
        key(&mut pane, "t");

        assert_eq!(pane.take_effects(), vec![Effect::Scope(Scope::Turn)]);
    }

    fn key(pane: &mut DiffPane, name: &str) -> KeyOutcome {
        pane.key(&Key {
            name: name.to_owned(),
            modifiers: ob_gui_api::Modifiers::NONE,
        })
    }

    fn section(name: &str, error: Option<&str>, files: usize) -> RepoSection {
        RepoSection {
            name: name.to_owned(),
            error: error.map(str::to_owned),
            files,
            head: None,
            index: None,
        }
    }

    #[test]
    fn enter_opens_the_lines_a_gap_row_left_out() {
        let text = " x\n".repeat(20);
        let diff = format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,20 +1,22 @@\n+start\n{text}+end\n"
        );
        let files = ob_diff::parse_diff(&diff).expect("diff");
        let note = FileNote {
            path: "a.rs".to_owned(),
            hidden: false,
            reason: None,
            same_as: None,
            items: Vec::new(),
            text: Vec::new(),
            source: None,
            hunks: vec![HunkNote {
                blocks: vec![
                    BlockNote {
                        reason: None,
                        note: None,
                        key: None,
                        judged: None,
                    },
                    BlockNote {
                        reason: None,
                        note: None,
                        key: None,
                        judged: None,
                    },
                ],
                item: None,
            }],
        };
        let focus = vec![Some(FileFocus {
            note,
            context: 1,
            relaxed_context: 3,
        })];
        let mut pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());
        pane.refresh(files, focus);
        while !pane.state().on_gap() {
            let at = pane.state().cursor();
            key(&mut pane, "j");
            assert!(pane.state().cursor() > at, "no gap row in the diff");
        }
        let before = pane.state().layout().len();

        let outcome = key(&mut pane, "enter");

        assert_eq!(outcome, KeyOutcome::Consumed);
        assert!(pane.state().layout().len() > before);
    }

    #[test]
    fn a_file_picked_from_the_list_takes_the_cursor_and_closes_it() {
        let files = vec![file("a.rs", "x"), file("b.rs", "y")];
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
        pane.set_repos(vec![section("app", None, 1), section("lib", None, 1)]);

        key(&mut pane, "l");
        let opened = pane.listing();
        key(&mut pane, "j");
        key(&mut pane, "j");
        let staged = key(&mut pane, "s");
        key(&mut pane, "enter");

        assert_eq!(
            (
                opened,
                staged,
                pane.listing(),
                pane.state().current_file(),
                pane.refused()
            ),
            (Some(1), KeyOutcome::Consumed, None, Some(1), None)
        );
    }

    #[test]
    fn new_files_close_the_list_so_its_cursor_cannot_land_on_another_file() {
        let mut pane = DiffPane::new(
            vec![file("a.rs", "x")],
            Theme::darcula(),
            DiffConfig::default(),
        );
        pane.pick(Pick::List);

        pane.set_files(vec![file("0.rs", "x"), file("a.rs", "x")], Vec::new());
        let replaced = pane.listing();
        pane.pick(Pick::List);
        pane.refresh(vec![file("1.rs", "x"), file("a.rs", "x")], Vec::new());

        assert_eq!((replaced, pane.listing()), (None, None));
    }

    #[test]
    fn a_header_with_no_file_keeps_the_list_open_and_escape_closes_it() {
        let mut pane = DiffPane::new(
            vec![file("a.rs", "x")],
            Theme::darcula(),
            DiffConfig::default(),
        );
        pane.set_repos(vec![
            section("bad", Some("boom"), 0),
            section("app", None, 1),
        ]);

        pane.pick(Pick::List);
        pane.pick(Pick::Row(0));
        let kept = pane.listing().is_some();
        key(&mut pane, "escape");

        assert_eq!((kept, pane.listing()), (true, None));
    }

    #[test]
    fn the_bar_names_the_repo_of_the_file_and_counts_failed_repos() {
        let repos = [
            section("app", None, 1),
            section("bad", Some("boom"), 0),
            section("lib", None, 2),
        ];

        assert_eq!(
            [bar_text(&repos, Some(1), 3), bar_text(&repos[..1], None, 0)],
            [
                (
                    "lib \u{b7} 2 of 3 files".to_owned(),
                    Some("1 of 3 repos failed".to_owned())
                ),
                ("No files".to_owned(), None)
            ]
        );
    }

    #[test]
    fn the_text_columns_leave_room_for_the_bar_number_and_sign() {
        let pane = DiffPane::new(Vec::new(), Theme::darcula(), DiffConfig::default());

        assert_eq!(
            pane.columns_for((800.0, 8.0)),
            Columns {
                line: 92,
                half: 42,
                words: 86,
                note: 98,
            }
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
    fn following_goes_to_the_signalled_edit_and_keys_step_through_the_earlier_ones() {
        let none = ob_gui_api::Modifiers::NONE;
        let trail = |seq, latest| Trail {
            seq: Some(seq),
            latest: Some(latest),
            recent: vec![latest, 0],
        };
        let files = vec![file("a.rs", "x"), file("b.rs", "y"), file("c.rs", "z")];
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
        pane.set_trail(trail(1, 2));
        let off = pane.state().current_file();
        press(&mut pane, "f", none);
        let turned_on = pane.state().current_file();
        pane.set_trail(trail(2, 1));
        let signalled = pane.state().current_file();
        press(&mut pane, ",", none);
        let older = pane.state().current_file();
        pane.set_trail(trail(2, 1));
        let unchanged = pane.state().current_file();
        press(&mut pane, ".", none);

        assert_eq!(
            [
                off,
                turned_on,
                signalled,
                older,
                unchanged,
                pane.state().current_file()
            ],
            [Some(0), Some(2), Some(1), Some(0), Some(0), Some(1)]
        );
    }

    #[test]
    fn following_lands_on_the_edited_line() {
        let before = vec![
            file("a.rs", "x"),
            numbered("b.rs", &["one", "two", "three"]),
        ];
        let after = vec![file("a.rs", "x"), numbered("b.rs", &["one", "two", "3"])];
        let mut pane = DiffPane::new(before, Theme::darcula(), DiffConfig::default());
        press(&mut pane, "f", ob_gui_api::Modifiers::NONE);

        pane.refresh(after.clone(), Vec::new());
        let unsignalled = stands_on(&pane).0;
        press(&mut pane, "g", ob_gui_api::Modifiers::NONE);
        pane.set_trail(Trail {
            seq: Some(1),
            latest: Some(1),
            recent: vec![1],
        });
        let signalled = stands_on(&pane).0;
        pane.show(Scope::Branch, after, Vec::new());
        pane.forget_edits();
        press(&mut pane, "g", ob_gui_api::Modifiers::NONE);
        press(&mut pane, ",", ob_gui_api::Modifiers::NONE);
        let another_scope = (pane.state().current_file(), stands_on(&pane).0 == "+3\n");

        assert_eq!(
            (unsignalled.as_str(), signalled.as_str(), another_scope),
            ("+3\n", "+3\n", (Some(1), false))
        );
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

    fn numbered(path: &str, lines: &[&str]) -> FileDiff {
        let body: String = lines.iter().flat_map(|line| ["+", line, "\n"]).collect();
        let count = lines.len();
        ob_diff::parse_diff(&format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n{body}"
        ))
        .unwrap_or_default()
        .remove(0)
    }

    /// The text of the cursor's row and its distance from the top.
    fn stands_on(pane: &DiffPane) -> (String, usize) {
        let state = pane.state();
        let offset = state.cursor().saturating_sub(state.top());
        (state.selected_text(), offset)
    }

    #[test]
    fn a_reload_keeps_the_cursor_line_its_offset_and_the_folds() {
        let long = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let mut pane = DiffPane::new(
            vec![numbered("a.rs", &["x"]), numbered("b.rs", &long)],
            Theme::darcula(),
            DiffConfig::default(),
        );
        pane.resized(Size {
            width: 800,
            height: 100,
        });
        for name in ["n", "c", "n", "j", "j", "j", "j", "j", "j"] {
            key(&mut pane, name);
        }
        let before = stands_on(&pane);

        let grown = ["new", "a", "b", "c", "d", "e", "f", "g", "h"];
        pane.refresh(
            vec![numbered("a.rs", &["x"]), numbered("b.rs", &grown)],
            Vec::new(),
        );

        let folded = pane
            .state()
            .layout()
            .window(0, usize::MAX)
            .iter()
            .filter(|row| matches!(row, Row::Added { id, .. } if id.file == 0))
            .count();
        assert_eq!((stands_on(&pane), folded), (before, 0));
    }

    #[test]
    fn a_reload_matches_the_file_by_repo_as_well_as_path() {
        let repos = [section("app", None, 1), section("lib", None, 1)];
        let mut pane = DiffPane::new(
            vec![numbered("a.rs", &["x"]), numbered("a.rs", &["y"])],
            Theme::darcula(),
            DiffConfig::default(),
        );
        pane.set_repos(repos.to_vec());
        pane.goto_file(1);

        pane.expect_repos(&[section("app", None, 0), section("lib", None, 1)]);
        pane.refresh(vec![numbered("a.rs", &["y", "z"])], Vec::new());
        let alone = pane.state().current_file();
        pane.set_repos(vec![section("app", None, 0), section("lib", None, 1)]);
        pane.expect_repos(&repos);
        pane.refresh(
            vec![numbered("a.rs", &["x"]), numbered("a.rs", &["y", "z"])],
            Vec::new(),
        );

        assert_eq!((alone, pane.state().current_file()), (Some(0), Some(1)));
    }

    #[test]
    fn the_wheel_scrolls_down_on_a_negative_delta_and_keeps_a_part_row() {
        let lines = ["a"; 40];
        let mut pane = DiffPane::new(
            vec![numbered("a.rs", &lines)],
            Theme::darcula(),
            DiffConfig::default(),
        );
        pane.resized(Size {
            width: 800,
            height: 200,
        });
        let tops = [-12.0, -12.0, -40.0, 20.0].map(|pixels| {
            pane.pick(Pick::Wheel(pixels));
            pane.state().top()
        });

        assert_eq!(tops, [0, 1, 3, 2]);
    }

    #[test]
    fn only_lines_wholly_drawn_at_the_measured_size_are_read() {
        let lines = ["a"; 40];
        let mut pane = DiffPane::new(
            vec![numbered("a.rs", &lines)],
            Theme::darcula(),
            DiffConfig::default(),
        );
        pane.fit_mode(true, None);
        pane.resized(Size {
            width: 800,
            height: 200,
        });
        let id = HunkId { file: 0, hunk: 0 };
        let drawn = |pane: &mut DiffPane, height: f32| {
            pane.measured.set(Some((800.0, 8.0)));
            let columns = pane.columns_for((800.0, 8.0));
            pane.state.set_columns(Some(columns), pane.rows);
            pane.framed = pane.frame();
            pane.painted.set(height);
            pane.read_lines()
        };

        pane.framed = pane.frame();
        let unmeasured = pane.read_lines();
        let cut = drawn(&mut pane, 99.0);
        pane.scroll(20);
        let unpainted = pane.read_lines();
        let below = drawn(&mut pane, 40.0);

        assert_eq!(
            (unmeasured, cut, unpainted.len()),
            (Vec::new(), vec![(id, 0), (id, 1)], 2)
        );
        assert_eq!(below, [(id, 18), (id, 19)]);
    }

    #[test]
    fn a_wheel_that_moves_the_cursor_ends_the_selection() {
        let lines = ["a"; 40];
        let mut pane = DiffPane::new(
            vec![numbered("a.rs", &lines)],
            Theme::darcula(),
            DiffConfig::default(),
        );
        pane.resized(Size {
            width: 800,
            height: 200,
        });
        key(&mut pane, "v");
        pane.pick(Pick::Wheel(-400.0));

        assert_eq!(pane.state().selection(), None);
    }

    #[test]
    fn the_wheel_moves_the_file_column_without_moving_the_diff() {
        let files: Vec<FileDiff> = (0..20).map(|at| file(&format!("{at}.rs"), "x")).collect();
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
        pane.resized(Size {
            width: 800,
            height: 200,
        });

        pane.pick(Pick::ColumnWheel(-60.0));

        assert_eq!((pane.column_first(), pane.state().cursor()), (3, 0));
    }

    #[test]
    fn a_choice_made_in_one_pane_is_shared_and_taken_up_by_another() {
        let pane = || {
            DiffPane::new(
                vec![file("a.rs", "x")],
                Theme::darcula(),
                DiffConfig::default(),
            )
        };
        let (mut first, mut second, mut read_only) = (pane(), pane(), pane().read_only());
        let start = first.sync_prefs(DiffPrefs::default());
        for name in ["a", "h", "f"] {
            key(&mut first, name);
        }
        let chosen = first.sync_prefs(DiffPrefs::default()).expect("a choice");
        let taken = (second.sync_prefs(chosen), second.prefs());
        read_only.sync_prefs(chosen);
        key(&mut read_only, "h");
        let from_read_only = read_only.sync_prefs(chosen);

        let all = DiffPrefs {
            everything: true,
            relaxed: false,
            threads_hidden: true,
            follow: true,
            item_names: false,
            signatures: ob_gui_diff::Signatures::Changed,
            highlight: ob_gui_diff::Highlight::Characters,
            matters: false,
        };
        assert_eq!((start, chosen, taken), (None, all, (None, all)));
        assert_eq!(
            (from_read_only, read_only.following()),
            (
                Some(DiffPrefs {
                    threads_hidden: false,
                    ..all
                }),
                false
            )
        );
    }

    #[test]
    fn a_narrow_host_draws_unified_until_a_layout_is_picked() {
        let files = vec![file("a.rs", "x")];
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
        let mut fit = |narrow, picked| {
            pane.fit_mode(narrow, picked);
            pane.state().mode()
        };

        let by_width = [fit(true, None), fit(false, None)];
        let picked = [fit(false, Some(Mode::Inline)), fit(true, Some(Mode::Split))];

        assert_eq!(
            (by_width, picked),
            ([Mode::Inline, Mode::Split], [Mode::Inline, Mode::Split])
        );
    }

    #[test]
    fn switching_the_layout_reports_the_one_now_shown() {
        let files = vec![file("a.rs", "x")];
        let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());

        let by_key = press(&mut pane, "m", ob_gui_api::Modifiers::NONE);
        pane.pick(Pick::Command(Command::Layout(Mode::Split)));

        assert_eq!(
            (by_key, pane.take_effects()),
            (
                vec![Effect::Layout(Mode::Inline)],
                vec![Effect::Layout(Mode::Split)]
            )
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
            (Tone::Context, (syntax, Token::InkMuted, "\u{a0}\u{a0}")),
            (
                Tone::Added,
                (Some(Token::DiffAddedInk), Token::DiffAddedInk, "+\u{a0}"),
            ),
            (
                Tone::Removed,
                (
                    Some(Token::DiffRemovedInk),
                    Token::DiffRemovedInk,
                    "\u{2212}\u{a0}",
                ),
            ),
        ];
        for (tone, drawn) in cases {
            assert_eq!(
                (text_token(tone, syntax), gutter_token(tone), sign(tone)),
                drawn,
                "{tone:?}"
            );
        }
    }

    #[test]
    fn only_a_changed_run_of_spaces_is_underlined() {
        let cases = [(true, "  "), (true, "\t"), (true, "two"), (false, " ")];

        assert_eq!(
            cases.map(|(changed, text)| underlined(changed, text)),
            [true, true, false, false]
        );
    }

    #[test]
    fn only_changed_words_are_bold() {
        assert_eq!(
            [true, false].map(weight),
            [FontWeight::BOLD, FontWeight::NORMAL]
        );
    }
}
