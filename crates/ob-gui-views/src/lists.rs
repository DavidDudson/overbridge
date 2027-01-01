//! The ticket and PR list panes of the orchestration tabs.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ob_gui_api::metrics::graph::ZOOM_STEP;
use ob_gui_api::{Card, HeaderChecks, HeaderJob, JobState, Key, KeyOutcome, Pane, Token, key_name};
use ob_prlist::PrAction;
use ob_proto::gui::{LevelMapping, PrRow, Prs, Worklist, WorklistScope};
use ob_worklist::{SortState, age_since};

use crate::bound::{Bound, Chorded};
use crate::call::{
    ActionCall, Subject, guess_decide_call, level_mapping_call, loop_start_call, loop_stop_call,
    silence_toggle_call, thaw_call,
};
use crate::epic_graph;
use crate::fetch::Fetch;
use crate::graph_view::GraphView;
use crate::key::{PrKind, ViewKey};
use crate::level_fields::mapping_of;
use crate::lines::{Span, ViewLine, error_line, jump, step};
use crate::matches::{self, GuessLine, Matches};
use crate::prs::{Entry, RowAct, Stage, listing, offers, stacks, stage_of};
use crate::reviews::{
    Bucket, PrCard, ReviewSection, ReviewTarget, RowChoice, Sort, Standing, arranged, change_lines,
    row_lines, targets,
};
use crate::slot::Slot;
use crate::ticket_reader::TicketReader;
use crate::top::header_job;
use crate::work_decor::pr_spans;
use crate::work_detail::{self, WorkDetail};
use crate::work_graph::{self, WorkGraph};
use crate::work_groups::{self, GroupHead, Grouping};
use crate::work_held::{HeldWorkspaceList, HeldWorkspaces};
use crate::work_kanban::{self, KanbanBoard};
use crate::work_picks::{self, Looping, Picks};
use crate::work_start::{PickKey, Starts};
use crate::work_table::{self, DEFAULT_SORT, WorkLine, WorkTable};
use crate::worklist::{
    Chip, ChipState, Query, Row, blocked, chip_states, in_project, projects_of, row_identity,
    row_key, selected_after, ticket_rows,
};

/// What the Work screen shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkView {
    #[default]
    List,
    Graph,
    /// A column per tracker status.
    Kanban,
    /// The frozen and iceboxed workspaces.
    Held,
}

impl WorkView {
    const fn next(self) -> Self {
        match self {
            Self::List => Self::Graph,
            Self::Graph => Self::Kanban,
            Self::Kanban => Self::Held,
            Self::Held => Self::List,
        }
    }
}

fn own_key(name: &str) -> bool {
    delta(name).is_some()
        || Chip::ALL.into_iter().any(|chip| chip.key() == name)
        || matches!(
            name,
            "/" | "x" | "n" | "r" | "q" | "e" | "z" | "Z" | "v" | "m"
        )
        || work_table::SORT_KEYS.contains(&name)
}

fn delta(name: &str) -> Option<isize> {
    match name {
        "down" | "j" => Some(1),
        "up" | "k" => Some(-1),
        _other => None,
    }
}

const fn selected_at(mut line: ViewLine, on: bool) -> ViewLine {
    line.selected = on;

    line
}

fn joined(row: ViewLine) -> ViewLine {
    let mut spans = Vec::new();
    for span in row.spans.into_iter().filter(|span| !span.text.is_empty()) {
        let gap = (!spans.is_empty()).then(|| Span::new("  ", span.token));
        let mark = span.mark.map(|mark| Span::mark(mark, Token::InkMuted));
        spans.extend(gap);
        spans.push(Span { mark: None, ..span });
        spans.extend(mark);
    }

    ViewLine {
        spans,
        selected: row.selected,
    }
}

/// Ranked by the server.
const HIDDEN: &str = "That ticket is hidden by a filter or a fold";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Level {
    #[default]
    Tasks,
    Epics,
}

/// Nothing to say while a failure says why there is no list.
fn loading_line(above: &[ViewLine]) -> Option<ViewLine> {
    above
        .is_empty()
        .then(|| ViewLine::plain("Loading tickets…", Token::InkMuted))
}

#[derive(Debug)]
pub struct WorklistPane {
    slot: Slot<Worklist>,
    /// The scope the user chose; none shows the configured list.
    scope: Option<WorklistScope>,
    query: Query,
    chips: BTreeSet<Chip>,
    blocked: Blocked,
    cursor: usize,
    wants_filter: bool,
    call: Option<ActionCall>,
    refused: Option<String>,
    sort: SortState,
    now_ms: i64,
    wants_refresh: bool,
    wants_reader: bool,
    open: Option<Goto>,
    bound: Bound,
    grouping: Grouping,
    folded: BTreeSet<(Grouping, String)>,
    reopen: Option<(String, usize)>,
    needs_you: BTreeSet<String>,
    starts: Starts,
    looping: Looping,
    shown_as: WorkView,
    held: HeldWorkspaces,
    graph_view: GraphView,
    level: Level,
    initiative: Option<String>,
    side: Side,
}

/// Whether the list holds blocked tickets back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Blocked {
    #[default]
    Hidden,
    Shown,
}

/// What the column beside the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Side {
    #[default]
    Ticket,
    Matches,
}

impl Default for WorklistPane {
    fn default() -> Self {
        Self {
            slot: Slot::default(),
            scope: None,
            query: Query::default(),
            chips: BTreeSet::new(),
            blocked: Blocked::default(),
            cursor: 0,
            wants_filter: false,
            call: None,
            refused: None,
            sort: DEFAULT_SORT,
            now_ms: 0,
            wants_refresh: false,
            wants_reader: false,
            open: None,
            bound: Bound::default(),
            grouping: Grouping::default(),
            folded: BTreeSet::new(),
            reopen: None,
            needs_you: BTreeSet::new(),
            starts: Starts::default(),
            looping: Looping::default(),
            shown_as: WorkView::default(),
            held: HeldWorkspaces::default(),
            graph_view: GraphView::default(),
            level: Level::Tasks,
            initiative: None,
            side: Side::default(),
        }
    }
}

impl WorklistPane {
    /// Empty until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The view this pane reads.
    #[must_use]
    pub fn view_key(&self) -> ViewKey {
        self.scope.map_or(ViewKey::Worklist, ViewKey::WorklistScope)
    }

    #[must_use]
    pub const fn chosen_scope(&self) -> Option<WorklistScope> {
        self.scope
    }

    /// The scope on screen: the chosen one, else the one the config gives every repo.
    #[must_use]
    pub fn scope(&self) -> Option<WorklistScope> {
        self.scope.or_else(|| self.slot.model()?.scope)
    }

    /// Drops the list held for the old scope. Returns whether the scope changed.
    pub fn choose_scope(&mut self, scope: WorklistScope) -> bool {
        if self.scope() == Some(scope) {
            return false;
        }
        self.scope = Some(scope);
        self.slot = Slot::default();
        self.cursor = 0;
        self.starts.cancel_pick();

        true
    }

    #[must_use]
    pub fn project(&self) -> Option<&str> {
        self.query.project.as_deref()
    }

    /// The repos to narrow to, the chosen one included while it has no ticket.
    #[must_use]
    pub fn projects(&self) -> Vec<String> {
        self.slot
            .model()
            .map_or_else(BTreeSet::new, projects_of)
            .into_iter()
            .chain(self.project())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    pub fn choose_project(&mut self, project: Option<String>) {
        let kept = self.selected_key();
        self.query.project = project;
        self.starts.cancel_pick();
        self.reselect(kept.as_deref());
        self.graph_view.ask_reveal();
    }

    /// A chosen scope that was never read holds no list yet.
    const fn unread(&self, list: &Worklist) -> bool {
        self.scope.is_some() && list.at == 0 && list.rows.is_empty()
    }

    fn empty_text(&self, list: &Worklist) -> String {
        if self.unread(list) {
            return "Loading tickets…".to_owned();
        }
        let project = self.project();
        let has_tickets = list
            .rows
            .iter()
            .any(|work| project.is_none_or(|project| in_project(work, project)));
        if has_tickets {
            let held = self.hides_blocked()
                && !ticket_rows(list, &self.query, &self.chips, &self.needs_you).is_empty();
            if held {
                return "Every matching ticket is blocked. Show blocked to see them.".to_owned();
            }
            return "No tickets match. Clear a filter to see more.".to_owned();
        }
        let none = match self.scope() {
            Some(WorklistScope::Assigned) => "No tickets assigned to you",
            Some(WorklistScope::Unassigned) => "No unassigned tickets",
            Some(WorklistScope::All) => "No open tickets",
            Some(WorklistScope::Unknown) | None => "No tickets",
        };

        project.map_or_else(|| none.to_owned(), |project| format!("{none} in {project}"))
    }

    /// Each key the config binds here, with its label.
    #[must_use]
    pub fn bound_keys(&self) -> Vec<(String, String)> {
        self.bound.keys()
    }

    /// Why the config's bindings could not be read.
    #[must_use]
    pub fn bindings_fault(&self) -> Option<String> {
        self.bound.fault()
    }

    /// The config's window chords as (chord, label).
    #[must_use]
    pub fn window_keys(&self) -> Vec<(String, String)> {
        self.bound.window_keys()
    }

    /// None when the config binds nothing to `chord`.
    #[must_use]
    pub fn chord(&self, chord: &str, ws: Option<&str>) -> Option<Chorded> {
        self.bound.chord(chord, ws)
    }

    /// Every ticket read, whatever the filter shows.
    #[must_use]
    pub fn total(&self) -> usize {
        self.slot.model().map_or(0, |list| list.rows.len())
    }

    /// Keeps the cursor on its ticket. Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let kept = self.selected_key();
        let key = self.view_key();
        let changed = self.slot.refresh(fetch, &key);
        self.reselect(kept.as_deref());
        if let Some(list) = self.slot.model() {
            self.starts.drop_unlisted_pick(&list.rows);
        }
        if changed {
            self.graph_view.ask_reveal();
        }

        changed
    }

    pub fn refresh_bindings(&mut self, fetch: &dyn Fetch) -> bool {
        self.bound.refresh(fetch)
    }

    #[must_use]
    pub const fn prompting(&self) -> bool {
        self.bound.prompting()
    }

    pub fn prompt_key(&mut self, key: &Key, typed: Option<&str>) {
        self.call = self.bound.typed(key, typed);
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    pub fn ran(&mut self, result: Result<String, String>) {
        self.bound.ran(result);
    }

    pub fn posted(&mut self, result: Result<(), String>) {
        self.refused = result.err();
    }

    pub const fn take_open(&mut self) -> Option<Goto> {
        self.open.take()
    }

    pub fn start_in(&mut self, repo: &str) {
        let Some(list) = self.slot.model() else {
            return;
        };
        if let Some(row) = self.shown(list).get(self.cursor) {
            self.call = self.starts.begin_in(row.work, repo);
        }
    }

    pub fn cancel_pick(&mut self) {
        self.starts.cancel_pick();
    }

    pub fn started(&mut self, repo: &str, id: &str, result: Result<(), String>) {
        self.starts.answered(repo, id, result);
    }

    #[must_use]
    pub fn picks(&self) -> Option<Picks> {
        // All holds other people's tickets, which are not the user's to pick up
        if self.scope() == Some(WorklistScope::All) {
            return None;
        }

        work_picks::picks(&*self.narrowed()?, &self.starts, &self.looping)
    }

    /// Takes the loop queue from the armadas view. Returns whether to redraw.
    pub fn apply_armadas(&mut self, body: &str) -> bool {
        self.looping.apply(body)
    }

    pub fn choose_at_once(&mut self, at_once: u32) {
        self.looping.choose(at_once);
    }

    /// Loops every ready ticket the list is narrowed to.
    pub fn loop_all(&mut self) {
        let items = self.narrowed().map_or_else(Vec::new, |list| {
            work_picks::loop_items(&list, &self.looping)
        });
        if !items.is_empty() {
            self.call = Some(loop_start_call(&items, self.looping.at_once()));
        }
    }

    pub fn stop_loop(&mut self) {
        self.call = Some(loop_stop_call());
    }

    /// The first line says what started; a later one is a warning to show.
    pub fn looped(&mut self, result: Result<String, String>) {
        self.refused = match result {
            Ok(out) => out.split_once('\n').map(|(_, rest)| rest.trim().to_owned()),
            Err(why) => Some(why),
        }
        .filter(|why| !why.is_empty());
    }

    pub fn start_pick(&mut self, key: &str, repo: &str) {
        let Some(list) = self.slot.model() else {
            return;
        };
        if let Some(work) = list.rows.iter().find(|work| row_key(work) == key) {
            self.call = self.starts.begin_in(work, repo);
        }
    }

    fn begin_start(&mut self) {
        let Some(list) = self.slot.model() else {
            return;
        };
        if let Some(row) = self.shown(list).get(self.cursor) {
            self.call = self.starts.begin(row.work);
        }
    }

    pub const fn set_now(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
    }

    pub const fn take_refresh(&mut self) -> bool {
        std::mem::replace(&mut self.wants_refresh, false)
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn select(&mut self, index: usize) {
        self.starts.cancel_pick();
        if let Some(list) = self.slot.model() {
            let last = self.shown(list).len().saturating_sub(1);
            self.cursor = index.min(last);
        }
    }

    /// Opens or closes the levels and matches panel.
    pub const fn toggle_matches(&mut self) {
        self.side = match self.side {
            Side::Ticket => Side::Matches,
            Side::Matches => Side::Ticket,
        };
    }

    /// The panel's content while it is open.
    #[must_use]
    pub fn matches(&self) -> Option<Matches> {
        (self.side == Side::Matches)
            .then(|| self.slot.model().map(matches::matches))
            .flatten()
    }

    #[must_use]
    pub fn guesses_to_check(&self) -> usize {
        self.slot
            .model()
            .map_or(0, |list| matches::matches(list).guesses.len())
    }

    /// The level mapping the list was read with.
    #[must_use]
    pub fn levels(&self) -> LevelMapping {
        self.slot
            .model()
            .map_or_else(LevelMapping::default, |list| list.levels.clone())
    }

    /// Queues the save of the edited fields, in the order of `LEVEL_FIELDS`.
    pub fn save_levels(&mut self, texts: &[String]) {
        self.call = Some(level_mapping_call(&mapping_of(texts)));
    }

    pub fn answer_guess(&mut self, guess: &GuessLine, link: bool) {
        self.call = Some(guess_decide_call(guess, link));
    }

    #[must_use]
    pub fn detail(&self) -> Option<WorkDetail> {
        let list = self.slot.model()?;

        self.shown(list).get(self.cursor).map(|row| {
            let mut detail = work_detail::detail(list, row, self.now_ms);
            detail
                .lines
                .extend(self.starts.notes(row.work).into_iter().map(Into::into));
            detail.start = self.starts.buttons(row.work, "Start loop");

            detail
        })
    }

    /// Queue the full-screen reader on the selected ticket.
    pub const fn ask_reader(&mut self) {
        self.wants_reader = true;
    }

    pub fn take_reader(&mut self) -> Option<TicketReader> {
        if !std::mem::take(&mut self.wants_reader) {
            return None;
        }
        let list = self.slot.model()?;

        self.shown(list)
            .get(self.cursor)
            .map(|row| TicketReader::on_row(row.work))
    }

    fn forget_hidden(&mut self) {
        if self.refused.as_deref() == Some(HIDDEN) {
            self.refused = None;
        }
    }

    pub fn select_key(&mut self, key: &str) {
        let Some(list) = self.slot.model() else {
            return;
        };
        let at = |pane: &Self| {
            pane.shown(list)
                .iter()
                .position(|row| row_key(row.work) == key)
        };
        let mut found = at(self);
        if found.is_none() && self.hides_blocked() {
            self.blocked = Blocked::Shown;
            found = at(self);
            if found.is_none() {
                self.blocked = Blocked::Hidden;
            }
        }
        match found {
            Some(index) => {
                self.starts.cancel_pick();
                self.cursor = index;
                self.graph_view.ask_reveal();
                self.refused = None;
            }
            None => self.refused = Some(HIDDEN.to_owned()),
        }
    }

    pub fn sort_by(&mut self, column: &str) {
        let kept = self.selected_key();
        if let Some(list) = self.slot.model() {
            self.sort = work_table::head_sort(list, self.sort, column);
        }
        self.reselect(kept.as_deref());
        self.graph_view.ask_reveal();
    }

    fn arranged<'model>(&self, list: &'model Worklist) -> (Vec<Row<'model>>, Vec<GroupHead>) {
        let mut rows = ticket_rows(list, &self.query, &self.chips, &self.needs_you);
        if self.hides_blocked() {
            rows.retain(|row| !blocked(row.work));
        }
        let mut rows = work_table::sorted(list, &rows, self.sort);
        if self.graph_on() && self.epic_level() {
            let drawn = epic_graph::keys(list, &rows, self.initiative());
            rows.retain(|row| {
                epic_graph::epic_of(row.work).is_some_and(|key| drawn.contains(&key))
            });
        }
        if self.graph_on() {
            return (rows, Vec::new());
        }
        if self.shown_as == WorkView::Kanban {
            return (work_kanban::ordered(list, rows), Vec::new());
        }

        work_groups::grouped(list, rows, self.grouping, &self.folded, &self.needs_you)
    }

    /// The graph draws what blocks what, and the Blocked chip asks for them.
    fn hides_blocked(&self) -> bool {
        self.blocked == Blocked::Hidden && !self.graph_on() && !self.chips.contains(&Chip::Blocked)
    }

    #[must_use]
    pub fn shows_blocked(&self) -> bool {
        self.blocked == Blocked::Shown
    }

    pub fn set_show_blocked(&mut self, show: bool) {
        let kept = self.selected_key();
        self.blocked = if show {
            Blocked::Shown
        } else {
            Blocked::Hidden
        };
        self.reselect(kept.as_deref());
    }

    fn shown<'model>(&self, list: &'model Worklist) -> Vec<Row<'model>> {
        self.arranged(list).0
    }

    pub fn set_needs_you(&mut self, needs_you: BTreeSet<String>) {
        let kept = self.selected_key();
        self.needs_you = needs_you;
        self.reselect(kept.as_deref());
    }

    #[must_use]
    pub const fn grouping(&self) -> Grouping {
        self.grouping
    }

    pub fn set_grouping(&mut self, grouping: Grouping) {
        let kept = self.selected_key();
        self.grouping = grouping;
        self.reselect(kept.as_deref());
    }

    #[must_use]
    pub fn graph_on(&self) -> bool {
        self.shown_as == WorkView::Graph
    }

    #[must_use]
    pub const fn work_view(&self) -> WorkView {
        self.shown_as
    }

    pub fn show(&mut self, view: WorkView) {
        let kept = self.selected_key();
        self.shown_as = view;
        if view == WorkView::Held {
            self.bound.cancel();
            self.side = Side::Ticket;
        }
        self.starts.cancel_pick();
        self.reselect(kept.as_deref());
        self.graph_view.ask_reveal();
    }

    /// The workspaces the Held view lists from; `unread` says why there may be none yet.
    pub fn set_held(&mut self, cards: &[Card], unread: Option<&'static str>) {
        self.held.set(cards, unread);
    }

    #[must_use]
    pub fn held(&self) -> HeldWorkspaceList {
        self.held
            .list(&self.query.filter, self.now_ms, self.refused.as_deref())
    }

    pub fn thaw(&mut self, ws: &str) {
        self.refused = None;
        self.call = Some(thaw_call(ws));
    }

    fn held_key(&mut self, name: &str) -> KeyOutcome {
        if let Some(by) = delta(name).or_else(|| jump(name)) {
            self.held
                .move_by(&self.query.filter, |at, len| step(at, by, len));
        } else if name == "v" {
            self.show(WorkView::List);
        } else if name == "/" {
            self.wants_filter = true;
        } else if name == "z" {
            if let Some(ws) = self.held.selected(&self.query.filter).map(str::to_owned) {
                self.thaw(&ws);
            }
        } else {
            return KeyOutcome::Ignored;
        }

        KeyOutcome::Consumed
    }

    #[must_use]
    pub fn graph(&self) -> Option<WorkGraph> {
        let list = self.slot.model()?;

        let shown = self.shown(list);
        if !self.epic_level() {
            return Some(work_graph::graph(
                list,
                &shown,
                self.cursor,
                self.looping.members(),
            ));
        }

        Some(epic_graph::graph(
            list,
            &shown,
            &epic_graph::View {
                selected: shown.get(self.cursor).map(|row| row.work),
                needs_you: &self.needs_you,
                initiative: self.initiative(),
                now_ms: self.now_ms,
            },
        ))
    }

    #[must_use]
    pub fn epic_level(&self) -> bool {
        self.level == Level::Epics
    }

    pub fn set_epic_level(&mut self, epic_level: bool) {
        let kept = self.selected_key();
        self.level = if epic_level {
            Level::Epics
        } else {
            Level::Tasks
        };
        self.reselect(kept.as_deref());
        self.graph_view.ask_fit();
    }

    #[must_use]
    pub fn initiatives(&self) -> Vec<(String, String)> {
        self.slot
            .model()
            .map_or_else(Vec::new, epic_graph::initiatives)
    }

    #[must_use]
    pub fn initiative(&self) -> Option<&str> {
        let wanted = self.initiative.as_deref()?;
        self.initiatives()
            .iter()
            .any(|(key, _)| key == wanted)
            .then_some(wanted)
    }

    pub fn set_initiative(&mut self, initiative: Option<String>) {
        let kept = self.selected_key();
        self.initiative = initiative;
        self.reselect(kept.as_deref());
        self.graph_view.ask_fit();
    }

    fn next_initiative(&mut self) {
        let all = self.initiatives();
        let after = self.initiative().map_or(0, |now| {
            all.iter()
                .position(|(key, _)| key == now)
                .map_or(0, |at| at.saturating_add(1))
        });
        self.set_initiative(all.get(after).map(|(key, _)| key.clone()));
    }

    pub fn pick_node(&mut self, index: usize) {
        let Some(list) = self.slot.model() else {
            return;
        };
        let shown = self.shown(list);
        if !self.epic_level() {
            if index < shown.len() {
                self.select(index);
            }
            return;
        }
        let Some(key) = epic_graph::keys(list, &shown, self.initiative())
            .into_iter()
            .nth(index)
        else {
            return;
        };
        let inside = |row: &Row<'_>| epic_graph::epic_of(row.work).as_ref() == Some(&key);
        let waiting = |row: &Row<'_>| {
            self.needs_you.contains(&row.work.url) || self.needs_you.contains(&row.work.id)
        };
        let found = shown
            .iter()
            .position(|row| inside(row) && waiting(row))
            .or_else(|| shown.iter().position(inside));
        if let Some(key) = found
            .and_then(|at| shown.get(at))
            .map(|row| row_key(row.work).to_owned())
        {
            self.set_epic_level(false);
            self.select_key(&key);
        }
    }

    #[must_use]
    pub const fn graph_view(&self) -> &GraphView {
        &self.graph_view
    }

    pub const fn graph_view_mut(&mut self) -> &mut GraphView {
        &mut self.graph_view
    }

    fn graph_keys(&mut self, name: &str) -> bool {
        match name {
            "v" => self.show(self.shown_as.next()),
            "h" | "left" if self.crosses_columns(name) => self.move_column(-1),
            "l" | "right" if self.crosses_columns(name) => self.move_column(1),
            "+" | "=" if self.graph_on() => self.graph_view.zoom_by(ZOOM_STEP),
            "-" if self.graph_on() => self.graph_view.zoom_by(ZOOM_STEP.recip()),
            "0" if self.graph_on() => self.graph_view.ask_fit(),
            "t" if self.graph_on() && !self.bound.takes(name) => {
                self.set_epic_level(!self.epic_level());
            }
            "g" if self.graph_on() && self.epic_level() && !self.bound.takes(name) => {
                self.next_initiative();
            }
            "e" | "z" | "Z" if self.shown_as != WorkView::List => {}
            _other => return false,
        }

        true
    }

    fn crosses_columns(&self, name: &str) -> bool {
        self.shown_as == WorkView::Kanban && !self.bound.takes(name)
    }

    fn move_column(&mut self, by: isize) {
        if let Some(list) = self.slot.model() {
            self.cursor = work_kanban::across(&self.shown(list), self.cursor, by);
        }
        self.forget_hidden();
    }

    /// Selects the ticket `key`, if the board still shows it.
    pub fn select_card(&mut self, key: &str) -> bool {
        let found = self.slot.model().and_then(|list| {
            self.shown(list)
                .iter()
                .position(|row| row_identity(row.work) == key)
        });
        if let Some(index) = found {
            self.select(index);
        }

        found.is_some()
    }

    /// The card menu's Open.
    pub fn open_card(&mut self, key: &str) {
        if self.select_card(key) {
            self.open_selected();
        }
    }

    /// The card menu's Start.
    pub fn start_card(&mut self, key: &str) {
        if self.select_card(key) {
            self.begin_start();
        }
    }

    /// The card menu's Silence and Unsilence.
    pub fn silence_card(&mut self, key: &str) {
        if self.select_card(key) {
            self.call = self.silence_call();
        }
    }

    pub fn fold(&mut self, group: &str) {
        let kept = self.selected_key();
        let entry = (self.grouping, group.to_owned());
        if !self.folded.remove(&entry) {
            self.folded.insert(entry);
        }
        self.reselect(kept.as_deref());
    }

    fn group_keys(&mut self, name: &str) -> bool {
        match name {
            "e" => self.set_grouping(self.grouping.next()),
            "z" => self.fold_selected(),
            "Z" => self.fold_all(),
            _other => return false,
        }

        true
    }

    fn fold_selected(&mut self) {
        if let Some((group, at)) = self.reopen.take()
            && at == self.cursor
            && self.folded.remove(&(self.grouping, group.clone()))
        {
            self.select_group(&group);
            return;
        }
        let group = self.slot.model().and_then(|list| {
            let shown = self.shown(list);
            let row = shown.get(self.cursor)?;

            self.grouping.key(row.work).map(Cow::into_owned)
        });
        if let Some(group) = group {
            self.fold(&group);
            self.select_group(&group);
            self.reopen = Some((group, self.cursor));
        }
    }

    fn select_group(&mut self, group: &str) {
        let Some(list) = self.slot.model() else {
            return;
        };
        let (rows, heads) = self.arranged(list);
        let start = heads
            .iter()
            .find(|head| head.key == group)
            .map_or(self.cursor, |head| head.before);
        self.cursor = start.min(rows.len().saturating_sub(1));
    }

    fn fold_all(&mut self) {
        let kept = self.selected_key();
        let grouping = self.grouping;
        if self.folded.iter().any(|(of, _)| *of == grouping) {
            self.folded.retain(|(of, _)| *of != grouping);
        } else if let Some(list) = self.slot.model() {
            let keys = list.rows.iter().filter_map(|work| grouping.key(work));
            self.folded
                .extend(keys.map(|key| (grouping, key.into_owned())));
        }
        self.reselect(kept.as_deref());
    }

    fn panel_keys(&mut self, name: &str) -> bool {
        let ours = name == "m";
        if ours {
            self.toggle_matches();
        }

        ours
    }

    fn act(&mut self, name: &str) -> bool {
        if let Some(chip) = Chip::ALL.into_iter().find(|chip| chip.key() == name) {
            self.toggle(chip);
        } else if name == "/" {
            self.wants_filter = true;
        } else if self.graph_keys(name)
            || self.group_keys(name)
            || self.panel_keys(name)
            || self.open_keys(name)
        {
        } else if name == "x" {
            self.call = self.silence_call();
        } else if name == "n" {
            self.begin_start();
        } else if name == "r" {
            self.starts.clear_refused();
            self.wants_refresh = true;
        } else if work_table::SORT_KEYS.contains(&name) {
            self.press_sort(name);
        } else if self.bound.takes(name) && !own_key(name) {
            let row = self
                .slot
                .model()
                .and_then(|list| self.shown(list).get(self.cursor).map(|row| row.work));
            self.call = self.bound.press(name, row.map(Subject::from));
        } else {
            return false;
        }

        true
    }

    /// The keys that open the selected ticket: in the browser, or full screen in the window.
    fn open_keys(&mut self, name: &str) -> bool {
        match name {
            "o" => self.open_selected(),
            "enter" if !self.bound.takes(name) => self.ask_reader(),
            _ => return false,
        }

        true
    }

    #[must_use]
    pub fn scroll_row(&self) -> usize {
        if self.shown_as == WorkView::Held {
            return self.held.cursor(&self.query.filter);
        }
        let heads = self.slot.model().map_or(0, |list| {
            self.arranged(list)
                .1
                .iter()
                .filter(|head| head.before <= self.cursor)
                .count()
        });

        self.cursor.saturating_add(heads)
    }

    fn press_sort(&mut self, name: &str) {
        let kept = self.selected_key();
        if let Some(list) = self.slot.model() {
            self.sort = work_table::key_sort(list, self.sort, name);
        }
        self.reselect(kept.as_deref());
    }

    fn open_selected(&mut self) {
        let Some(detail) = self.detail() else {
            return;
        };
        self.refused = detail
            .link
            .is_none()
            .then(|| work_detail::no_link(&detail.key));
        self.open = detail.link.map(Goto::Url);
    }

    fn silence_call(&self) -> Option<ActionCall> {
        let list = self.slot.model()?;
        let row = self.shown(list).get(self.cursor).map(|row| row.work)?;

        (!row.url.is_empty()).then(|| silence_toggle_call(&row.url))
    }

    fn selected_key(&self) -> Option<String> {
        let list = self.slot.model()?;

        self.shown(list)
            .get(self.cursor)
            .map(|row| row_identity(row.work))
    }

    fn reselect(&mut self, key: Option<&str>) {
        self.forget_hidden();
        if let Some(list) = self.slot.model() {
            self.cursor = selected_after(&self.shown(list), key, self.cursor);
        }
    }

    pub fn set_filter(&mut self, filter: &str) {
        let kept = self.selected_key();
        filter.clone_into(&mut self.query.filter);
        self.reselect(kept.as_deref());
        self.graph_view.ask_reveal();
    }

    pub fn toggle(&mut self, chip: Chip) {
        let kept = self.selected_key();
        if !self.chips.remove(&chip) {
            self.chips.insert(chip);
        }
        self.reselect(kept.as_deref());
        self.graph_view.ask_reveal();
    }

    #[must_use]
    pub fn chips(&self) -> [ChipState; 8] {
        chip_states(self.narrowed().as_deref(), &self.chips, &self.needs_you)
    }

    /// The held list, cut to the chosen repo.
    fn narrowed(&self) -> Option<Cow<'_, Worklist>> {
        let list = self.slot.model()?;
        let Some(project) = self.project() else {
            return Some(Cow::Borrowed(list));
        };
        let mut cut = list.clone();
        cut.rows.retain(|work| in_project(work, project));

        Some(Cow::Owned(cut))
    }

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.query.filter
    }

    pub const fn take_filter_focus(&mut self) -> bool {
        std::mem::replace(&mut self.wants_filter, false)
    }

    #[must_use]
    pub fn table(&self) -> WorkTable {
        let mut table = WorkTable {
            above: self.fault_lines(),
            ..WorkTable::default()
        };
        let Some(list) = self.slot.model() else {
            table.below.extend(loading_line(&table.above));
            return table;
        };
        table.above.extend(self.read_lines(list));
        table.heads = work_table::heads(list, self.sort);
        let (shown, groups) = self.arranged(list);
        table.groups = groups;
        table.rows = shown
            .iter()
            .enumerate()
            .map(|(index, row)| WorkLine {
                line: selected_at(
                    work_table::cells(list, row, self.now_ms),
                    index == self.cursor,
                ),
                badges: work_table::badges(row),
            })
            .collect();
        let empty = table.rows.is_empty() && table.groups.is_empty();
        table.below.extend(self.end_lines(list, empty));

        table
    }

    /// What failed or was refused, then the starts under way.
    fn fault_lines(&self) -> Vec<ViewLine> {
        self.slot
            .error()
            .into_iter()
            .chain(self.refused.as_deref())
            .map(error_line)
            .chain(self.starts.lines())
            .collect()
    }

    /// How old the read is, then the config keys.
    fn read_lines(&self, list: &Worklist) -> impl Iterator<Item = ViewLine> {
        i64::try_from(list.at)
            .ok()
            .filter(|at| *at > 0 && self.now_ms > 0)
            .map(|at| age_since(at, self.now_ms))
            .filter(|read| !read.is_empty())
            .map(|read| ViewLine::plain(format!("read {read} ago"), Token::InkMuted))
            .into_iter()
            .chain(self.bound.lines(self.slot.error().is_some()))
    }

    /// Why nothing is listed, then what could not be read.
    fn end_lines(&self, list: &Worklist, empty: bool) -> impl Iterator<Item = ViewLine> {
        empty
            .then(|| ViewLine::plain(self.empty_text(list), Token::InkMuted))
            .into_iter()
            .chain(
                list.notes
                    .iter()
                    .map(|note| ViewLine::plain(note.as_str(), Token::StatusAttention)),
            )
    }

    #[must_use]
    pub fn kanban(&self) -> KanbanBoard {
        let mut above = self.fault_lines();
        let Some(list) = self.slot.model() else {
            let below = loading_line(&above).into_iter().collect();

            return KanbanBoard {
                columns: Vec::new(),
                above,
                below,
            };
        };
        above.extend(self.read_lines(list));
        let shown = self.shown(list);

        KanbanBoard {
            columns: work_kanban::columns(&shown, self.cursor),
            above,
            below: self.end_lines(list, shown.is_empty()).collect(),
        }
    }

    /// A ticket each, then what could not be read.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let table = self.table();
        let mut rows: Vec<_> = table.rows.into_iter().map(|row| joined(row.line)).collect();
        for head in table.groups.iter().rev() {
            let fold = if head.open { "▾" } else { "▸" };
            let text = format!("{fold} {}  {}", head.title, head.summary);
            rows.insert(head.before, ViewLine::plain(text, Token::InkBright));
        }

        table
            .above
            .into_iter()
            .chain(rows)
            .chain(table.below)
            .collect()
    }
}

impl Pane<Vec<ViewLine>> for WorklistPane {
    fn title(&self) -> String {
        "Work".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if self.shown_as == WorkView::Held {
            return self.held_key(&name);
        }
        if let PickKey::Used(call) = self.starts.pick_key(&name) {
            self.call = call;
        } else if let Some(by) = delta(&name).or_else(|| {
            jump(&name).filter(|_| !(self.bound.takes(&name) || self.graph_on() && name == "g"))
        }) {
            let len = self.slot.model().map_or(0, |list| self.shown(list).len());
            self.cursor = step(self.cursor, by, len);
            self.graph_view.ask_reveal();
            self.forget_hidden();
        } else if !self.act(&name) {
            return KeyOutcome::Ignored;
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Goto {
    Url(String),
    Workspace(String),
    /// The workspace, else the URL once the workspace is no longer listed.
    WorkspaceOr(String, String),
    /// The record of a removed workspace.
    Finished(String),
}

/// What the cursor can rest on: a row, or a folded section's head.
#[derive(Debug)]
enum Stop<'list> {
    Head(Standing),
    Row(Standing, Entry<'list>),
}

impl Stop<'_> {
    fn is_on(&self, url: &str) -> bool {
        matches!(self, Self::Row(_, entry) if entry.row.url == url)
    }
}

fn found(query: &ob_gui_api::Query, row: &PrRow) -> bool {
    query.is_empty()
        || query.finds(&[
            format!("{}#{}", row.repo, row.number).as_str(),
            &row.title,
            &row.author,
            row.review.as_ref().map_or("", |env| env.ws.as_str()),
        ])
}

/// Workspaces by the repo name and number of the PR each is on.
pub type Homes = BTreeMap<(String, u64), String>;

/// Grouped by what to do about each.
#[derive(Debug)]
pub struct PrsPane {
    bound: Bound,
    mine: Slot<Prs>,
    asked: Slot<Prs>,
    yours: bool,
    /// The workspace on each PR of yours, by repo name and number.
    homes: Homes,
    sort: Sort,
    cursor: usize,
    call: Option<ActionCall>,
    open: Option<Goto>,
    refused: Option<String>,
    /// Stacks of yours shown layer by layer, by bottom PR URL.
    expanded: BTreeSet<String>,
    folded: Vec<Standing>,
    query: ob_gui_api::Query,
    /// Calls behind `call`, when one key is about several PRs.
    queued: Vec<ActionCall>,
    refresh: Option<PrKind>,
    /// A merge asked of a row: it takes the shell's second press.
    merge: Option<ActionCall>,
    /// What the server answered to the last action.
    said: Option<String>,
}

impl Default for PrsPane {
    fn default() -> Self {
        Self {
            bound: Bound::prs(),
            mine: Slot::default(),
            asked: Slot::default(),
            yours: false,
            homes: Homes::new(),
            sort: Sort::default(),
            cursor: 0,
            call: None,
            open: None,
            refused: None,
            expanded: BTreeSet::new(),
            folded: vec![Standing::Asked(Bucket::Silenced)],
            query: ob_gui_api::Query::default(),
            queued: Vec::new(),
            refresh: None,
            merge: None,
            said: None,
        }
    }
}

impl PrsPane {
    /// Empty until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the config's `bindings.prs` keys. Returns whether to redraw.
    pub fn refresh_bindings(&mut self, fetch: &dyn Fetch) -> bool {
        self.bound.refresh(fetch)
    }

    #[must_use]
    pub fn bound_keys(&self) -> Vec<(String, String)> {
        self.bound.keys()
    }

    #[must_use]
    pub const fn prompting(&self) -> bool {
        self.bound.prompting()
    }

    pub fn prompt_key(&mut self, key: &Key, typed: Option<&str>) {
        self.call = self.bound.typed(key, typed);
    }

    pub fn ran(&mut self, result: Result<String, String>) {
        self.bound.ran(result);
    }

    fn press_bound(&mut self, name: &str) -> bool {
        if !self.bound.takes(name) {
            return false;
        }
        let row = self.selected().map(Subject::from);
        self.call = self.bound.press(name, row);

        true
    }

    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch, kind: PrKind) -> bool {
        let kept = self.selected().map(|row| row.url.clone());
        let slot = match kind {
            PrKind::Prs => &mut self.mine,
            PrKind::Reviews => &mut self.asked,
        };
        let changed = slot.refresh(fetch, &ViewKey::Prs(kind));
        self.reselect(kept.as_deref());

        changed
    }

    /// The reviews list is on screen, was read without fault or note and holds nothing.
    #[must_use]
    pub fn no_reviews(&self) -> bool {
        !self.yours
            && self.asked.error().is_none()
            && self.refused.is_none()
            && self
                .asked
                .model()
                .is_some_and(|list| list.rows.is_empty() && list.note.is_none())
    }

    #[must_use]
    pub fn waiting(&self) -> usize {
        self.asked.model().map_or(0, |list| {
            arranged(&list.rows, self.sort)
                .iter()
                .filter(|(bucket, _)| *bucket == Bucket::Ready)
                .count()
        })
    }

    /// Your pull requests with nothing left between them and a merge. A gated one waits on its gate.
    pub fn ready_to_merge(&self) -> impl Iterator<Item = &PrRow> {
        self.mine
            .model()
            .into_iter()
            .flat_map(|list| &list.rows)
            .filter(|row| stage_of(row) == Stage::Ready)
            .filter(|row| row.silenced != Some(true))
    }

    /// The reviews asked of you that are ready for you, in the list's order.
    pub fn to_review(&self) -> impl Iterator<Item = &PrRow> {
        self.asked
            .model()
            .into_iter()
            .flat_map(|list| arranged(&list.rows, self.sort))
            .filter(|(bucket, _)| *bucket == Bucket::Ready)
            .map(|(_, row)| row)
    }

    /// Your gated pull requests, by repo name and number.
    pub fn gated(&self) -> impl Iterator<Item = &PrRow> {
        self.mine
            .model()
            .into_iter()
            .flat_map(|list| &list.rows)
            .filter(|row| row.gated == Some(true))
    }

    /// One call a time; take until none is left.
    pub fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take().or_else(|| self.queued.pop())
    }

    pub const fn take_open(&mut self) -> Option<Goto> {
        self.open.take()
    }

    /// The list the user asked to have read again from GitHub.
    pub const fn take_refresh(&mut self) -> Option<PrKind> {
        self.refresh.take()
    }

    /// One key can queue several calls, so a later success never hides an earlier failure.
    pub fn posted(&mut self, result: Result<String, String>) {
        match result {
            Ok(said) => self.said = Some(said).filter(|said| !said.is_empty()),
            Err(why) => {
                self.said = None;
                self.refused = Some(why);
            }
        }
    }

    pub fn say(&mut self, note: &str) {
        self.said = Some(note.to_owned());
    }

    pub const fn take_merge(&mut self) -> Option<ActionCall> {
        self.merge.take()
    }

    /// The PR a row action would be about, with what it offers.
    #[must_use]
    pub fn row_offers(&self) -> Option<(String, Vec<RowAct>)> {
        let row = self.selected()?;
        let offers = offers(row);
        (!offers.is_empty()).then(|| (format!("{}#{}", row.repo, row.number), offers))
    }

    /// Does `act` to the selected row, or says why its PR does not allow it.
    pub fn press(&mut self, act: RowAct) {
        let Some(row) = self.selected() else {
            return;
        };
        if !offers(row).contains(&act) {
            self.refused = Some(format!(
                "{}: not for a PR that is {}",
                act.label(),
                stage_of(row).title().to_lowercase()
            ));
            return;
        }
        if matches!(act, RowAct::Pr(PrAction::Merge | PrAction::Auto)) && self.is_stacked_above(row)
        {
            self.refused = Some(format!(
                "{}: start from the bottom of the stack",
                act.label()
            ));
            return;
        }
        // auto-merge merges a ready PR at once, so it takes the merge's confirmation
        let act = if act == RowAct::Pr(PrAction::Auto) && stage_of(row) == Stage::Ready {
            RowAct::Pr(PrAction::Merge)
        } else {
            act
        };
        let call = act.call(row);
        self.refused = None;
        self.said = None;
        if act == RowAct::Pr(PrAction::Merge) {
            self.merge = Some(call);
        } else {
            self.call = Some(call);
        }
    }

    /// The server merges a stack from its bottom, whichever layer asks.
    fn is_stacked_above(&self, row: &PrRow) -> bool {
        let list = if self.yours { &self.mine } else { &self.asked };
        list.model().is_some_and(|list| {
            stacks(list)
                .iter()
                .flatten()
                .any(|layer| layer.depth > 0 && layer.row.url == row.url)
        })
    }

    /// `A` turns auto-merge off where it is on.
    fn press_key(&mut self, act: RowAct) {
        let stops = RowAct::Pr(PrAction::NoAuto);
        let on = act == RowAct::Pr(PrAction::Auto)
            && self
                .selected()
                .is_some_and(|row| offers(row).contains(&stops));
        self.press(if on { stops } else { act });
    }

    fn grouped(&self) -> Vec<(Standing, Vec<Entry<'_>>)> {
        let Some(list) = self.shown().model() else {
            return Vec::new();
        };
        let groups: Vec<(Standing, Vec<Entry<'_>>)> = if self.yours {
            listing(list, &self.expanded)
                .into_iter()
                .map(|(stage, entries)| (Standing::Yours(stage), entries))
                .collect()
        } else {
            arranged(&list.rows, self.sort)
                .chunk_by(|(left, _), (right, _)| left == right)
                .filter_map(|rows| {
                    let (bucket, _) = rows.first()?;
                    let entries = rows.iter().map(|(_, row)| Entry {
                        row,
                        stack: Vec::new(),
                        depth: 0,
                        folded: false,
                    });
                    Some((Standing::Asked(*bucket), entries.collect()))
                })
                .collect()
        };
        groups
            .into_iter()
            .map(|(standing, entries)| {
                let entries = entries
                    .into_iter()
                    .filter(|entry| {
                        !self.searching() || entry.own().iter().any(|row| found(&self.query, row))
                    })
                    .collect::<Vec<_>>();
                (standing, entries)
            })
            .filter(|(_, entries)| !entries.is_empty())
            .collect()
    }

    /// The PRs screen draws no search field.
    const fn searching(&self) -> bool {
        !self.yours && !self.query.is_empty()
    }

    /// A search draws every section open without changing its fold.
    fn is_open(&self, standing: Standing) -> bool {
        self.searching() || !self.folded.contains(&standing)
    }

    fn stops(&self) -> Vec<Stop<'_>> {
        self.grouped()
            .into_iter()
            .flat_map(|(standing, entries)| {
                if self.is_open(standing) {
                    entries
                        .into_iter()
                        .map(|entry| Stop::Row(standing, entry))
                        .collect()
                } else {
                    vec![Stop::Head(standing)]
                }
            })
            .collect()
    }

    fn selected_stop(&self) -> Option<Stop<'_>> {
        self.stops().into_iter().nth(self.cursor)
    }

    fn selected_entry(&self) -> Option<Entry<'_>> {
        match self.selected_stop()? {
            Stop::Row(_, entry) => Some(entry),
            Stop::Head(_) => None,
        }
    }

    fn selected(&self) -> Option<&PrRow> {
        self.selected_entry().map(|entry| entry.row)
    }

    /// Lists only the rows `typed` finds.
    pub fn search(&mut self, typed: &str) {
        let kept = self.selected().map(|row| row.url.clone());
        self.query = ob_gui_api::Query::new(typed);
        self.reselect(kept.as_deref());
    }

    /// Folds or opens a section, keeping the cursor on its row, else on the folded head.
    pub fn toggle_section(&mut self, standing: Standing) {
        let kept = self.selected().map(|row| row.url.clone());
        if self.folded.contains(&standing) {
            self.folded.retain(|folded| *folded != standing);
        } else {
            self.folded.push(standing);
        }
        let stops = self.stops();
        let at = kept
            .and_then(|url| stops.iter().position(|stop| stop.is_on(&url)))
            .or_else(|| {
                stops.iter().position(|stop| match stop {
                    Stop::Head(head) => *head == standing,
                    Stop::Row(of, _) => *of == standing,
                })
            });
        self.cursor = at.unwrap_or_else(|| step(self.cursor, 0, stops.len()));
    }

    /// Moves the cursor to a listed row.
    pub fn select(&mut self, url: &str) {
        let at = self.stops().iter().position(|stop| stop.is_on(url));
        self.cursor = at.unwrap_or(self.cursor);
    }

    #[must_use]
    pub const fn yours(&self) -> bool {
        self.yours
    }

    #[must_use]
    pub const fn sort(&self) -> Sort {
        self.sort
    }

    /// Where each PR of yours is worked on; the list itself does not say.
    pub fn set_homes(&mut self, homes: Homes) {
        self.homes = homes;
    }

    fn with_yours(&self, card: PrCard, row: &PrRow) -> PrCard {
        if !self.yours {
            return card;
        }
        PrCard {
            workspace: self.home_of(row).map(str::to_owned),
            checks: checks_of(row),
            checks_cut: row.checks_cut == Some(true),
            ..card
        }
    }

    fn home_of(&self, row: &PrRow) -> Option<&str> {
        let repo = row.repo.rsplit('/').next()?;
        self.homes
            .get(&(repo.to_owned(), row.number))
            .map(String::as_str)
    }

    pub const fn show_yours(&mut self, yours: bool) {
        if self.yours != yours {
            self.yours = yours;
            self.cursor = 0;
        }
    }

    pub fn next_sort(&mut self) {
        let kept = self.selected().map(|row| row.url.clone());
        self.sort = self.sort.next();
        self.reselect(kept.as_deref());
    }

    /// The review workspaces the reviews asked of you name; none while yours are shown.
    #[must_use]
    pub fn listed_workspaces(&self) -> BTreeSet<&str> {
        self.asked
            .model()
            .into_iter()
            .flat_map(|list| &list.rows)
            .filter_map(|row| row.review.as_ref())
            .map(|env| env.ws.as_str())
            .collect()
    }

    /// How many reviews are asked of you.
    #[must_use]
    pub fn asked_count(&self) -> usize {
        self.asked.model().map_or(0, |list| list.rows.len())
    }

    #[must_use]
    pub fn cards(&self) -> Vec<ReviewSection> {
        let Some(list) = self.shown().model() else {
            return Vec::new();
        };
        let at = self.selected_stop();
        let on = self.selected();
        self.grouped()
            .into_iter()
            .map(|(standing, entries)| {
                let open = self.is_open(standing);
                ReviewSection {
                    standing,
                    count: entries.len(),
                    open,
                    ringed: matches!(&at, Some(Stop::Head(head)) if *head == standing),
                    cards: entries
                        .iter()
                        .filter(|_| open)
                        .map(|entry| {
                            let selected = on.is_some_and(|row| std::ptr::eq(row, entry.row));
                            self.with_yours(card(list, standing, entry, selected), entry.row)
                        })
                        .collect(),
                }
            })
            .collect()
    }

    /// What the menu of the row offers.
    #[must_use]
    pub fn choices(&self, url: &str) -> Vec<RowChoice> {
        let Some(entry) = self.stops().into_iter().find_map(|stop| match stop {
            Stop::Row(_, entry) if entry.row.url == url => Some(entry),
            Stop::Head(_) | Stop::Row(..) => None,
        }) else {
            return Vec::new();
        };
        let workspace = match (self.yours, self.home_of(entry.row)) {
            (true, Some(_)) => Some(RowChoice::Home),
            (false, _) if entry.row.review.is_some() => Some(RowChoice::Workspace),
            (true | false, _) => None,
        };
        let silenced = entry.own().iter().all(|row| row.silenced == Some(true));
        let silence = if silenced {
            RowChoice::Unsilence
        } else {
            RowChoice::Silence
        };
        workspace
            .into_iter()
            .chain(offers(entry.row).into_iter().map(RowChoice::Act))
            .chain([silence])
            .chain((!entry.stack.is_empty()).then_some(RowChoice::Stack))
            .chain([RowChoice::Open, RowChoice::Refresh])
            .collect()
    }

    /// Does a menu's choice to the row, which takes the cursor first.
    pub fn choose(&mut self, url: &str, choice: RowChoice) {
        self.select(url);
        if self.selected().is_none_or(|row| row.url != url) {
            return;
        }
        match choice {
            RowChoice::Act(act) => self.press(act),
            RowChoice::Silence | RowChoice::Unsilence => self.row_key("x"),
            RowChoice::Workspace | RowChoice::Home => self.row_key("enter"),
            RowChoice::Stack => self.toggle_stack(),
            RowChoice::Open if self.yours => self.open = Some(Goto::Url(url.to_owned())),
            RowChoice::Open => self.row_key("o"),
            RowChoice::Refresh => self.ask_refresh(),
        }
    }

    fn row_key(&mut self, name: &str) {
        if self.yours {
            self.act_yours(name);
        } else {
            self.act_review(name);
        }
    }

    fn ask_refresh(&mut self) {
        self.refused = None;
        self.refresh = Some(if self.yours {
            PrKind::Prs
        } else {
            PrKind::Reviews
        });
    }

    /// Folds or opens the section under the cursor, or your stack under it.
    fn space(&mut self) {
        match self.selected_stop() {
            Some(Stop::Row(_, entry)) if !entry.stack.is_empty() => self.toggle_stack(),
            Some(Stop::Head(standing) | Stop::Row(standing, _)) => self.toggle_section(standing),
            None => {}
        }
    }

    #[must_use]
    pub fn review_workspace(&self) -> Option<&str> {
        if self.yours {
            return None;
        }
        Some(self.selected()?.review.as_ref()?.ws.as_str())
    }

    #[must_use]
    pub fn review_targets(&self) -> Vec<ReviewTarget> {
        if self.yours {
            return Vec::new();
        }
        self.selected().map_or_default(targets)
    }

    fn reselect(&mut self, url: Option<&str>) {
        let stops = self.stops();
        let found = url.and_then(|url| stops.iter().position(|stop| stop.is_on(url)));
        self.cursor = found.unwrap_or_else(|| step(self.cursor, 0, stops.len()));
    }

    /// None until a list naming the PR has been read.
    #[must_use]
    pub fn url_of(&self, repo: &str, number: u64) -> Option<&str> {
        [&self.mine, &self.asked]
            .into_iter()
            .filter_map(Slot::model)
            .flat_map(|list| &list.rows)
            .find(|row| row.number == number && row.repo.rsplit('/').next() == Some(repo))
            .map(|row| row.url.as_str())
    }

    const fn shown(&self) -> &Slot<Prs> {
        if self.yours { &self.mine } else { &self.asked }
    }

    fn count(&self) -> usize {
        self.stops().len()
    }

    /// What the list says beside its rows: faults, the server's answers and notes.
    #[must_use]
    pub fn notices(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self
            .shown()
            .error()
            .into_iter()
            .chain(self.refused.as_deref())
            .map(error_line)
            .collect();
        out.extend(self.bound.lines(self.shown().error().is_some()));
        out.extend(
            self.said
                .iter()
                .flat_map(|said| said.lines())
                .map(|line| ViewLine::plain(line, Token::InkMuted)),
        );
        let Some(list) = self.shown().model() else {
            return out;
        };
        if list.review_env == Some(false) {
            out.push(ViewLine::plain(
                "review-env is off: no agent reads these",
                Token::StatusAttention,
            ));
        }
        out.extend(list.note.as_deref().map(error_line));
        if list.rows.is_empty() {
            out.push(ViewLine::plain("No PRs", Token::InkMuted));
        }

        out
    }

    fn entry_lines(&self, list: &Prs, entry: &Entry<'_>, selected: bool) -> Vec<ViewLine> {
        if self.yours {
            let mut line = yours_line(entry);
            line.spans.extend(pr_spans(entry.row, &list.columns));
            return vec![selected_at(line, selected)];
        }
        let [mut head, facts] = row_lines(entry.row, selected);
        head.spans.extend(pr_spans(entry.row, &list.columns));
        let change = selected.then(|| change_lines(entry.row));
        [head, facts]
            .into_iter()
            .chain(change.into_iter().flatten())
            .collect()
    }

    /// The list as text.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let tabs = if self.yours {
            "reviews [prs]".to_owned()
        } else {
            format!("[reviews] prs · sorted {}", self.sort.label())
        };
        let mut out = vec![ViewLine::plain(tabs, Token::InkMuted)];
        out.extend(self.notices());
        let Some(list) = self.shown().model() else {
            return out;
        };
        let at = self.selected_stop();
        let on = self.selected();
        for (standing, entries) in self.grouped() {
            let ringed = matches!(&at, Some(Stop::Head(head)) if *head == standing);
            let head = format!("{} ({})", standing.title(), entries.len());
            out.push(selected_at(ViewLine::plain(head, Token::InkBright), ringed));
            for entry in entries.iter().filter(|_| self.is_open(standing)) {
                let selected = on.is_some_and(|row| std::ptr::eq(row, entry.row));
                out.extend(self.entry_lines(list, entry, selected));
            }
        }

        out
    }

    fn act(&mut self, name: &str) -> bool {
        match name {
            "r" if !self.bound.takes(name) => {
                self.ask_refresh();
                true
            }
            " " if !self.bound.takes(name) => {
                self.space();
                true
            }
            "o" | "x" | "enter" => {
                self.row_key(name);
                true
            }
            // a binding the user set wins over the built-in key
            _other => {
                let held_has_it = matches!(name, "m" | "w")
                    && !self.yours
                    && self.selected().is_some_and(|row| row.review.is_some());
                let act = RowAct::named(name).filter(|_| !held_has_it && !self.bound.takes(name));
                act.map(|act| self.press_key(act)).is_some()
            }
        }
    }

    /// Folding from a layer leaves the cursor on the folded row.
    fn toggle_stack(&mut self) {
        let Some(bottom) = self
            .selected_entry()
            .and_then(|entry| entry.stack.first().map(|row| row.url.clone()))
        else {
            return;
        };
        let layers: Vec<String> = self
            .selected_entry()
            .map_or_default(|entry| entry.stack.iter().map(|row| row.url.clone()).collect());
        if layers.iter().any(|url| self.expanded.contains(url)) {
            self.expanded.retain(|url| !layers.contains(url));
        } else {
            self.expanded.extend(layers);
        }
        self.reselect(Some(&bottom));
    }

    fn act_yours(&mut self, name: &str) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        if name == "x" {
            let own = entry.own();
            let silence = own.iter().any(|row| row.silenced != Some(true));
            let calls: Vec<ActionCall> = own
                .iter()
                .rev()
                .filter(|row| (row.silenced != Some(true)) == silence)
                .map(|row| silence_toggle_call(&row.url))
                .collect();
            self.refused = None;
            self.queued = calls;
        } else {
            let url = entry.row.url.clone();
            self.open = Some(match self.home_of(entry.row).filter(|_| name == "enter") {
                Some(ws) => Goto::WorkspaceOr(ws.to_owned(), url),
                None => Goto::Url(url),
            });
        }
    }

    fn act_review(&mut self, name: &str) {
        let Some(row) = self.selected() else {
            return;
        };
        let url = row.url.clone();
        let ws = row.review.as_ref().map(|env| env.ws.clone());
        match name {
            "o" => self.open = Some(Goto::Url(url)),
            "x" => {
                self.refused = None;
                self.call = Some(silence_toggle_call(&url));
            }
            _enter => match ws {
                Some(ws) => self.open = Some(Goto::Workspace(ws)),
                None => self.refused = Some("This PR has no review workspace".to_owned()),
            },
        }
    }
}

fn card(list: &Prs, standing: Standing, entry: &Entry<'_>, selected: bool) -> PrCard {
    let pr = entry.row;
    let muted = entry.own().iter().any(|row| row.silenced == Some(true));
    let title = if muted { Token::InkMuted } else { Token::Ink };
    let mark = match (entry.stack.first(), entry.folded, entry.depth) {
        (Some(_), true, _) => "▸ ",
        (Some(_), false, 0) => "▾ ",
        _ => "",
    };
    let above = entry.stack.len().saturating_sub(1);
    let stacked = entry
        .folded
        .then(|| Span::new(format!("  +{above} stacked"), Token::InkMuted));
    let [_, facts] = row_lines(pr, false);

    PrCard {
        url: pr.url.clone(),
        reference: format!("{mark}{}#{}", pr.repo, pr.number),
        head: muted
            .then(|| Span::mark(crate::Mark::Silenced, Token::InkMuted))
            .into_iter()
            .chain([Span::new(pr.title.as_str(), title)])
            .chain(stacked)
            .chain(pr_spans(pr, &list.columns))
            .collect(),
        // the first span is the line's indent
        facts: facts.spans.into_iter().skip(1).collect(),
        change: if selected {
            change_lines(pr)
        } else {
            Vec::new()
        },
        selected,
        workspace: pr.review.as_ref().map(|env| env.ws.clone()),
        checks: None,
        checks_cut: false,
        standing,
        depth: entry.depth,
    }
}

/// None when the list names no job.
fn checks_of(row: &PrRow) -> Option<HeaderChecks> {
    let jobs: Vec<HeaderJob> = row
        .check_jobs
        .iter()
        .flatten()
        .filter_map(header_job)
        .collect();
    if jobs.is_empty() {
        return None;
    }
    let passed = jobs
        .iter()
        .filter(|job| matches!(job.state, JobState::Passed | JobState::Skipped));
    let pending = jobs.iter().filter(|job| !job.state.finished());
    let failing = jobs.iter().filter(|job| job.state == JobState::Failed);

    Some(HeaderChecks {
        passed: u64::try_from(passed.count()).unwrap_or(u64::MAX),
        pending: u64::try_from(pending.count()).unwrap_or(u64::MAX),
        failing: failing.map(|job| job.name.clone()).collect(),
        jobs,
    })
}

fn yours_line(entry: &Entry<'_>) -> ViewLine {
    let pr = entry.row;
    let mark = match (entry.stack.first(), entry.folded, entry.depth) {
        (None, ..) => "  ",
        (Some(_), true, _) => "▸ ",
        (Some(_), false, 0) => "▾ ",
        (Some(_), false, _) => "    ",
    };
    let muted = entry.own().iter().any(|row| row.silenced == Some(true));
    let silenced = muted.then(|| Span::mark(crate::Mark::Silenced, Token::InkMuted));
    let title = if muted { Token::InkMuted } else { Token::Ink };
    let above = entry.stack.len().saturating_sub(1);
    let stacked = entry
        .folded
        .then(|| Span::new(format!("  +{above} stacked"), Token::InkMuted));
    ViewLine {
        spans: std::iter::once(Span::new(
            format!("{mark}{}#{}", pr.repo, pr.number),
            Token::InkMuted,
        ))
        .chain(silenced)
        .chain([
            Span::new(format!(" {}", pr.title), title),
            Span::new(format!("  {}", pr.author), Token::InkMuted),
        ])
        .chain(stacked)
        .collect(),
        selected: false,
    }
}

impl Pane<Vec<ViewLine>> for PrsPane {
    fn title(&self) -> String {
        "PRs".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if let Some(by) = delta(&name).or_else(|| jump(&name).filter(|_| !self.bound.takes(&name)))
        {
            self.cursor = step(self.cursor, by, self.count());
        } else if name == "s" && !self.yours {
            self.next_sort();
        } else if !self.act(&name) && !self.press_bound(&name) {
            return KeyOutcome::Ignored;
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[cfg(test)]
mod tests {
    use ob_action::Action;
    use ob_gui_api::{Activity, Face, HoldFace, HoldKind, Modifiers};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use crate::fetch::FetchError;
    use crate::lines::Mark;

    use crate::call::start_call;
    use crate::work_start::StartButton;

    use super::*;

    const WORKLIST: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.full.json");
    const RANKED: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.ranked.json");
    const DECORATED: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.decorated.json");
    const PRS: &str = include_str!("../../../proto/fixtures/gui/gui-prs.full.json");

    struct Served(Result<String, FetchError>);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            self.0.clone()
        }
    }

    fn served(body: &str) -> Served {
        Served(Ok(body.to_owned()))
    }

    #[test]
    fn enter_queues_the_reader_on_the_selected_ticket_once() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));

        press(&mut pane, &["enter"]);
        let read = pane.take_reader();

        assert_eq!(
            read.and_then(|reader| reader.target().map(|target| target.id.clone())),
            Some("2".to_owned())
        );
        assert!(pane.take_reader().is_none());
    }

    #[test]
    fn the_epic_graph_narrows_by_initiative_and_a_picked_epic_opens_its_tickets() {
        let row = |id: &str, epic: &str, initiative: &str| {
            json!({
                "repo": "app", "id": id, "title": id, "url": "", "status": "todo",
                "labels": [], "blockedBy": [], "updatedAt": "",
                "epic": epic, "initiative": initiative,
            })
        };
        let rows = [row("1", "app#7", "12"), row("2", "app#8", "15")];
        let body = json!({"at": 0, "rows": rows, "notes": []}).to_string();
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&body));
        let shown = |pane: &WorklistPane| pane.graph().map(|graph| graph.nodes.len());

        press(&mut pane, &["v", "t"]);
        let all = shown(&pane);
        pane.select(1);
        press(&mut pane, &["g"]);
        let first = (shown(&pane), pane.initiative().map(str::to_owned));
        let held = pane
            .detail()
            .map(|detail| detail.lines[0].span.text.clone());
        press(&mut pane, &["g", "g"]);

        let round = (shown(&pane), pane.initiative().map(str::to_owned));
        pane.pick_node(1);

        assert_eq!(all, Some(2));
        assert_eq!(first, (Some(1), Some("12".to_owned())));
        assert_eq!(held.as_deref(), Some("app#1"));
        assert_eq!(round, (Some(2), None));
        assert_eq!((pane.epic_level(), pane.cursor()), (false, 1));
    }

    #[test]
    fn starting_a_suggestion_posts_the_call_and_holds_its_button() {
        let mut pane = WorklistPane::default();
        pane.refresh(&served(RANKED));
        let pick = pane.picks().expect("a ready ticket").picks.remove(0);
        let repo = pick.start[0].repo.clone();

        pane.start_pick(&pick.key, &repo);

        assert_eq!(pane.take_call(), Some(start_call(&repo, &pick.id)));
        let held = pane.picks().expect("still listed").picks.remove(0);
        assert!(held.start.iter().any(|offer| offer.starting));
    }

    #[test]
    fn a_prs_binding_runs_on_the_pr_under_the_cursor() {
        let bindings = r#"{"bindings":[],"prs":[{"key":"C","label":"copy link","digest":"d1"}]}"#;
        let mut pane = PrsPane::new();
        pane.refresh(&served(PRS), PrKind::Reviews);
        pane.refresh_bindings(&served(bindings));

        press(&mut pane, &["C"]);

        let args = pane.take_call().expect("a call").args;
        let word = |name: &str| args.get(name).and_then(Value::as_str);
        assert_eq!(word("key"), Some("C"));
        assert_eq!(word("id").and_then(|id| id.get(..1)), Some("#"));
    }

    fn press(pane: &mut impl Pane<Vec<ViewLine>>, names: &[&str]) {
        for name in names {
            pane.key(&Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn texts(lines: &[ViewLine]) -> Vec<String> {
        lines.iter().map(ViewLine::text).collect()
    }

    fn selected(lines: &[ViewLine]) -> Vec<usize> {
        lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| line.selected.then_some(index))
            .collect()
    }

    fn by_state_model() -> String {
        let row = |id: &str, status: &str, state: Option<&str>| {
            serde_json::json!({
                "repo": "app", "id": id, "title": id, "url": format!("u{id}"), "status": status,
                "state": state, "labels": [], "blockedBy": [], "updatedAt": "",
            })
        };

        serde_json::json!({
            "at": 0,
            "notes": [],
            "rows": [
                row("1", "todo", None),
                row("2", "in-progress", Some("In Review")),
                row("3", "todo", Some("Backlog")),
                row("4", "in-progress", Some("In Progress")),
                row("5", "todo", Some("backlog")),
            ],
        })
        .to_string()
    }

    #[test]
    fn the_board_has_a_column_per_tracker_state_and_the_keys_cross_them() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&by_state_model()));
        press(&mut pane, &["v", "v"]);
        let board = |pane: &WorklistPane| -> Vec<(String, Vec<String>)> {
            pane.kanban()
                .columns
                .into_iter()
                .map(|column| {
                    let ids = column.cards.into_iter().map(|card| card.id).collect();
                    (column.title, ids)
                })
                .collect()
        };
        let column = |title: &str, ids: &[&str]| {
            let ids = ids.iter().map(|&id| id.to_owned()).collect::<Vec<_>>();
            (title.to_owned(), ids)
        };
        assert_eq!(pane.work_view(), WorkView::Kanban);
        assert_eq!(
            board(&pane),
            [
                column("No status", &["1"]),
                column("Backlog", &["3", "5"]),
                column("In Progress", &["4"]),
                column("In Review", &["2"]),
            ]
        );

        pane.select(0);
        let at = |pane: &WorklistPane| pane.detail().map(|detail| detail.key);
        let mut walked = Vec::new();
        for key in ["l", "j", "l", "h"] {
            press(&mut pane, &[key]);
            walked.push(at(&pane));
        }
        assert_eq!(
            walked,
            ["app#3", "app#5", "app#4", "app#3"].map(|key| Some(key.to_owned()))
        );

        pane.set_filter("status:in-progress");
        assert_eq!(
            board(&pane),
            [column("In Progress", &["4"]), column("In Review", &["2"])]
        );
    }

    #[test]
    fn a_card_is_picked_by_its_link_and_a_bound_key_stays_the_configs() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&by_state_model()));
        press(&mut pane, &["v", "v"]);
        let at = |pane: &WorklistPane| pane.detail().map(|detail| detail.key);

        assert!(pane.select_card("app|u2"));
        assert!(!pane.select_card("app|u9"), "a ticket that left the board");
        assert_eq!(at(&pane), Some("app#2".to_owned()));

        pane.refresh_bindings(&served(
            r#"{"bindings":[{"key":"h","label":"say","prompt":"what","digest":"d1"}],"prs":[]}"#,
        ));
        press(&mut pane, &["h"]);
        assert_eq!(at(&pane), Some("app#2".to_owned()));
    }

    #[test]
    fn unlinked_twins_stay_apart_and_a_dependency_marks_its_card_blocked() {
        let row = |repo: &str, state: Option<&str>, blocked_by: &[&str]| {
            serde_json::json!({
                "repo": repo, "id": "5", "title": repo, "url": "", "status": "todo",
                "state": state, "labels": [], "blockedBy": blocked_by, "updatedAt": "",
            })
        };
        let model = serde_json::json!({
            "at": 0,
            "notes": [],
            "rows": [row("app", None, &[]), row("lib", Some("No status"), &["app#5"])],
        });
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&model.to_string()));
        pane.set_show_blocked(true);
        press(&mut pane, &["v", "v"]);

        assert!(pane.select_card("lib|5"));
        let columns = pane.kanban().columns;
        let seen: Vec<_> = columns
            .iter()
            .flat_map(|column| {
                column.cards.iter().map(|card| {
                    let marked = card.facts.iter().any(|fact| fact.text == "Blocked");
                    (column.state.as_deref(), card.selected, marked)
                })
            })
            .collect();
        assert_eq!(
            seen,
            [(None, false, false), (Some("No status"), true, true)]
        );

        let at = |pane: &WorklistPane| pane.detail().map(|detail| detail.key);
        pane.set_needs_you(BTreeSet::new());
        assert_eq!(at(&pane), Some("lib#5".to_owned()));
        let reread = model.to_string().replace(r#""at":0"#, r#""at":1"#);
        pane.refresh(&served(&reread));
        assert_eq!(at(&pane), Some("lib#5".to_owned()));
    }

    fn by_epic_model() -> String {
        let row = |id: &str, epic: Option<&str>, progress: bool| {
            let mut row = serde_json::json!({
                "repo": "app", "id": id, "title": id, "url": format!("u{id}"), "status": "todo",
                "labels": [], "blockedBy": [], "updatedAt": "",
            });
            if let Some(epic) = epic {
                row["epic"] = epic.into();
                row["epicTitle"] = format!("{epic} title").into();
            }
            if progress {
                row["epicProgress"] = serde_json::json!({"done": 2, "total": 3});
            }
            row
        };

        serde_json::json!({
            "at": 0,
            "notes": [],
            "rows": [
                row("1", None, false),
                row("2", Some("a"), true),
                row("3", Some("b"), false),
                row("4", Some("a"), true),
            ],
        })
        .to_string()
    }

    fn grouped_pane() -> WorklistPane {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&by_epic_model()));
        pane.set_needs_you(BTreeSet::from(["u4".to_owned()]));
        pane.set_grouping(Grouping::Epic);
        press(&mut pane, &["k", "k", "k"]);

        pane
    }

    #[test]
    fn a_ticket_that_stops_needing_you_leaves_the_cursor_on_its_row() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        pane.set_needs_you(BTreeSet::from([
            "https://example.test/2".to_owned(),
            "https://example.test/10".to_owned(),
        ]));
        pane.toggle(Chip::NeedsYou);
        press(&mut pane, &["j"]);
        let picked = pane.selected_key().expect("a row");
        let (_, url) = picked.split_once('|').expect("repo then link");

        pane.set_needs_you(BTreeSet::from([url.to_owned()]));

        assert_eq!(pane.selected_key(), Some(picked));
    }

    #[rstest]
    #[case::open(&[], &["▾ a title  2 of 3 done, 1 needs you", "2", "4", "▾ b title  0 need you", "3", "▾ No epic  0 need you", "1"])]
    #[case::fold_selected(&["j", "j", "z"], &["▾ a title  2 of 3 done, 1 needs you", "2", "4", "▸ b title  0 need you", "▾ No epic  0 need you", "1"])]
    #[case::fold_twice_reopens(&["j", "j", "z", "z"], &["▾ a title  2 of 3 done, 1 needs you", "2", "4", "▾ b title  0 need you", "3", "▾ No epic  0 need you", "1"])]
    #[case::fold_all(&["Z"], &["▸ a title  2 of 3 done, 1 needs you", "▸ b title  0 need you", "▸ No epic  0 need you"])]
    #[case::unfold_all(&["Z", "Z"], &["▾ a title  2 of 3 done, 1 needs you", "2", "4", "▾ b title  0 need you", "3", "▾ No epic  0 need you", "1"])]
    fn by_epic_heads_each_group_and_folds_it(#[case] keys: &[&str], #[case] expected: &[&str]) {
        let mut pane = grouped_pane();
        press(&mut pane, keys);

        let shown: Vec<_> = texts(&pane.lines())
            .into_iter()
            .map(|line| {
                if line.starts_with(['▾', '▸']) {
                    line
                } else {
                    line.split_whitespace()
                        .nth(2)
                        .unwrap_or_default()
                        .to_owned()
                }
            })
            .collect();

        assert_eq!(shown, expected);
    }

    fn by_repo_pane() -> WorklistPane {
        let row = |id: &str, repos: &[&str]| {
            json!({
                "repo": repos[0], "repos": repos, "id": id, "title": id, "url": format!("u{id}"),
                "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "",
            })
        };
        let rows = [
            row("1", &["web"]),
            row("2", &["api"]),
            row("3", &["web", "api"]),
            row("4", &["web"]),
        ];
        let body = json!({"at": 0, "rows": rows, "notes": []}).to_string();
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&body));

        pane
    }

    #[rstest]
    #[case::by_default(&[], &["▾ web  2 tickets, 0 need you", "1", "4", "▾ api  1 ticket, 0 need you", "2", "▾ api, web  1 ticket, 0 need you", "3"])]
    #[case::fold_selected(&["z"], &["▸ web  2 tickets, 0 need you", "▾ api  1 ticket, 0 need you", "2", "▾ api, web  1 ticket, 0 need you", "3"])]
    #[case::next_up(&["e"], &["1", "2", "3", "4"])]
    #[case::folds_are_per_grouping(&["z", "e", "e", "e"], &["▸ web  2 tickets, 0 need you", "▾ api  1 ticket, 0 need you", "2", "▾ api, web  1 ticket, 0 need you", "3"])]
    fn tickets_are_listed_once_under_their_repos(#[case] keys: &[&str], #[case] expected: &[&str]) {
        let mut pane = by_repo_pane();

        press(&mut pane, keys);

        let shown: Vec<_> = texts(&pane.lines())
            .into_iter()
            .map(|line| {
                if line.starts_with(['▾', '▸']) {
                    line
                } else {
                    line.split_whitespace()
                        .nth(2)
                        .unwrap_or_default()
                        .to_owned()
                }
            })
            .collect();
        assert_eq!(shown, expected);
    }

    #[test]
    fn a_repo_heading_counts_need_you_only_among_the_tickets_it_counts() {
        let mut pane = by_repo_pane();
        pane.set_needs_you(BTreeSet::from(["u1".to_owned(), "u2".to_owned()]));

        pane.set_filter("4");

        assert_eq!(texts(&pane.lines())[0], "▾ web  1 ticket, 0 need you");
    }

    #[test]
    fn the_graph_shows_the_tables_tickets_ungrouped_and_keeps_the_selection() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&by_epic_model()));
        pane.set_grouping(Grouping::Epic);
        let picked = pane.selected_key();

        press(&mut pane, &["v", "z"]);
        let graph = pane.graph().expect("a graph");

        assert!(pane.graph_on(), "v turns the graph on");
        assert_eq!(graph.nodes.len(), pane.table().rows.len());
        assert_eq!(pane.table().groups, []);
        assert_eq!(pane.selected_key(), picked);

        press(&mut pane, &["v"]);
        assert_eq!(pane.work_view(), WorkView::Kanban);
        press(&mut pane, &["v"]);
        assert_eq!(pane.work_view(), WorkView::Held);
        press(&mut pane, &["v"]);
        assert_eq!(pane.work_view(), WorkView::List);
    }

    fn held_card(ws: &str, iceboxed: bool, since: Option<u64>) -> Card {
        let hold = since.map(|since| HoldFace {
            kind: HoldKind::Frozen,
            label: "iceboxed".to_owned(),
            why: "",
            waits: Vec::new(),
            thaws: "",
            since: Some(since),
            thaw: true,
        });

        Card {
            ws: ws.to_owned(),
            activity: Activity::from_name("idle"),
            claims: Vec::new(),
            iceboxed,
            blocked: false,
            review: false,
            group: None,
            waiting_since: None,
            face: Face {
                hold,
                ..Face::default()
            },
            block: None,
            tasks: None,
            since: None,
            background: false,
        }
    }

    #[test]
    fn the_held_view_lists_iceboxed_workspaces_oldest_first_and_z_thaws_the_selected_one() {
        let mut pane = WorklistPane::new();
        pane.set_held(&[], Some("Loading workspaces…"));
        assert_eq!(pane.held().empty, "Loading workspaces…");
        let cards = [
            held_card("ws10", true, None),
            held_card("ws2", true, Some(2_000)),
            held_card("awake", false, None),
            held_card("ws1", true, Some(1_000)),
        ];
        pane.set_held(&cards, None);
        pane.refresh(&served(WORKLIST));
        pane.refresh_bindings(&served(
            r#"{"bindings":[{"key":"C","label":"say","prompt":"what","digest":"d1"}],"prs":[]}"#,
        ));
        press(&mut pane, &["C"]);
        assert!(pane.prompting());
        pane.show(WorkView::Held);
        assert!(!pane.prompting());
        let listed = |pane: &WorklistPane| -> Vec<String> {
            pane.held().rows.into_iter().map(|row| row.ws).collect()
        };
        assert_eq!(listed(&pane), ["ws1", "ws2", "ws10"]);

        press(&mut pane, &["j", "z"]);
        assert_eq!(pane.take_call(), Some(thaw_call("ws2")));

        pane.set_filter("WS1");
        assert_eq!(listed(&pane), ["ws1", "ws10"]);
        pane.set_filter("nothing");
        assert_eq!(pane.held().empty, "No held workspace matches the filter.");
        press(&mut pane, &["z"]);
        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn filtering_brings_a_panned_away_graph_back_to_the_selection() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&by_epic_model()));
        press(&mut pane, &["v"]);
        pane.graph_view_mut()
            .settle((800.0, 600.0), (900.0, 700.0), None);
        pane.graph_view_mut().move_by(-5000.0, -5000.0);

        pane.set_filter("");
        pane.graph_view_mut().settle(
            (800.0, 600.0),
            (900.0, 700.0),
            Some(((28.0, 28.0), (244.0, 138.0))),
        );

        assert!(pane.graph_view().pan().1 > -700.0);
    }

    #[test]
    fn switching_to_epics_keeps_the_selected_ticket() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&by_epic_model()));
        pane.set_grouping(Grouping::Flat);
        press(&mut pane, &["e"]);

        assert_eq!(pane.cursor(), 3);
    }

    #[test]
    fn scrolling_counts_the_headings_above_the_cursor() {
        let mut pane = grouped_pane();
        press(&mut pane, &["j", "j"]);

        assert_eq!((pane.cursor(), pane.scroll_row()), (2, 4));
    }

    #[test]
    fn tickets_show_readiness_epic_and_unreadable_repos_and_the_cursor_stays_on_a_row() {
        let mut pane = WorklistPane::new();
        assert_eq!(texts(&pane.lines()), ["Loading tickets…"]);

        assert!(pane.refresh(&served(WORKLIST)));
        pane.set_grouping(Grouping::Flat);
        press(&mut pane, &["j", "j", "j"]);

        assert_eq!(
            texts(&pane.lines()),
            [
                "Working  P0  s1  2  second  epic  dee  #12, conflict  You, re-approve · 1 open",
                "Can start  s1  1  first  No one  1",
                "lib: not readable"
            ]
        );
        assert_eq!(selected(&pane.lines()), [1]);
        assert_eq!(pane.refresh(&served(WORKLIST)), false);
    }

    #[rstest]
    #[case::by_default(&[], false, &["1", "2"])]
    #[case::shown(&[], true, &["1", "2", "3", "4"])]
    #[case::blocked_chip(&["3"], false, &["3", "4"])]
    #[case::graph(&["v"], false, &["1", "2", "3", "4"])]
    fn blocked_tickets_stay_off_the_list_until_asked_for(
        #[case] keys: &[&str],
        #[case] show: bool,
        #[case] expected: &[&str],
    ) {
        let row = |id: &str, status: &str, blockers: &[&str]| {
            json!({
                "repo": "app", "id": id, "title": id, "url": format!("u{id}"), "status": status,
                "labels": [], "blockedBy": blockers, "updatedAt": "",
            })
        };
        let rows = [
            row("1", "todo", &[]),
            row("2", "in_progress", &["9"]),
            row("3", "blocked", &[]),
            row("4", "todo", &["9"]),
        ];
        let body = json!({"at": 0, "rows": rows, "notes": []}).to_string();
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&body));

        press(&mut pane, keys);
        pane.set_show_blocked(show);

        assert_eq!(ids(&pane), expected);
    }

    fn one_blocked() -> WorklistPane {
        let row = |id: &str, status: &str| {
            json!({
                "repo": "app", "id": id, "title": id, "url": format!("u{id}"), "status": status,
                "labels": [], "blockedBy": [], "updatedAt": "",
            })
        };
        let rows = [row("1", "todo"), row("2", "blocked")];
        let body = json!({"at": 0, "rows": rows, "notes": []}).to_string();
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&body));

        pane
    }

    #[test]
    fn jumping_to_a_blocked_ticket_shows_blocked_and_selects_it() {
        let mut pane = one_blocked();

        pane.select_key("u2");

        assert!(pane.shows_blocked());
        assert_eq!(pane.cursor(), 1);
    }

    #[test]
    fn a_filter_that_only_finds_blocked_tickets_says_so() {
        let mut pane = one_blocked();

        pane.set_filter("2");

        assert_eq!(
            texts(&pane.lines()),
            ["Every matching ticket is blocked. Show blocked to see them."]
        );
    }

    fn listing(tickets: &[(&str, u8, Option<&str>, &str)]) -> Served {
        let rows: Vec<_> = tickets
            .iter()
            .map(|(id, priority, epic, updated)| {
                serde_json::json!({
                    "repo": "app",
                    "id": id,
                    "title": format!("title {id}"),
                    "url": format!("https://example.test/{id}"),
                    "status": "todo",
                    "labels": [],
                    "blockedBy": [],
                    "priority": priority,
                    "epicTitle": epic,
                    "updatedAt": updated,
                })
            })
            .collect();

        served(&serde_json::json!({ "at": 60_000, "rows": rows, "notes": [] }).to_string())
    }

    const MIXED: [(&str, u8, Option<&str>, &str); 3] = [
        ("2", 1, None, "2026-01-02T00:00:00Z"),
        ("10", 0, None, "2026-01-01T00:00:00Z"),
        ("1", 2, None, "2026-01-03T00:00:00Z"),
    ];

    fn ids(pane: &WorklistPane) -> Vec<String> {
        let table = pane.table();
        let at = table
            .heads
            .iter()
            .position(|head| head.id == "item")
            .expect("a ticket column");

        table
            .rows
            .iter()
            .map(|row| row.line.spans[at].text.clone())
            .collect()
    }

    fn sorted_head(pane: &WorklistPane) -> Vec<(&'static str, bool)> {
        pane.table()
            .heads
            .iter()
            .filter_map(|head| head.sorted.map(|desc| (head.id, desc)))
            .collect()
    }

    #[rstest]
    #[case::server_order(&[], ["2", "10", "1"], ("rank", false))]
    #[case::preset_skips_epic(&["s"], ["10", "2", "1"], ("priority", false))]
    #[case::second_preset(&["s", "s"], ["1", "2", "10"], ("item", false))]
    #[case::after_the_last_preset(&["s", "s", "s"], ["2", "10", "1"], ("rank", false))]
    #[case::column_right(&["]"], ["10", "2", "1"], ("priority", false))]
    #[case::column_left_wraps(&["<"], ["1", "2", "10"], ("updated", true))]
    #[case::reversed(&["]", "S"], ["1", "2", "10"], ("priority", true))]
    fn sort_keys_reorder_the_tickets(
        #[case] keys: &[&str],
        #[case] want: [&str; 3],
        #[case] head: (&str, bool),
    ) {
        let mut pane = WorklistPane::new();
        pane.refresh(&listing(&MIXED));

        press(&mut pane, keys);

        assert_eq!(ids(&pane), want);
        assert_eq!(sorted_head(&pane), [head]);
    }

    #[test]
    fn the_default_order_lists_tickets_in_progress_before_ready_ones() {
        let row = |id: &str, status: &str, rank: Option<u32>| {
            let mut row = json!({
                "repo": "app", "id": id, "title": id, "url": "", "status": status,
                "labels": [], "blockedBy": [], "updatedAt": "",
            });
            if let Some(rank) = rank {
                row["rank"] = json!(rank);
                row["ready"] = json!(status == "todo");
                row["stream"] = json!(1);
                row["reasons"] = json!([]);
                row["silenced"] = json!(false);
            }
            row
        };
        let rows = [
            row("ready", "todo", Some(1)),
            row("blocked", "blocked", Some(4)),
            row("later", "in-progress", Some(3)),
            row("first", "in-progress", Some(2)),
            row("unranked", "in-progress", None),
        ];
        let body = json!({"at": 0, "rows": rows, "notes": []}).to_string();
        let mut pane = WorklistPane::new();

        pane.refresh(&served(&body));
        pane.set_show_blocked(true);

        assert_eq!(
            ids(&pane),
            ["unranked", "first", "later", "ready", "blocked"]
        );
    }

    #[test]
    fn a_head_sorts_one_way_then_the_other_and_the_cursor_stays_on_its_ticket() {
        let mut pane = WorklistPane::new();
        pane.refresh(&listing(&MIXED));
        press(&mut pane, &["j"]);

        pane.sort_by("updated");
        let newest = (ids(&pane), pane.cursor());
        pane.sort_by("updated");
        let oldest = (ids(&pane), pane.cursor());

        assert_eq!(newest, (vec!["1".into(), "2".into(), "10".into()], 2));
        assert_eq!(oldest, (vec!["10".into(), "2".into(), "1".into()], 0));
    }

    #[test]
    fn the_epic_column_shows_only_when_a_ticket_has_one() {
        let heads = |served: &Served| {
            let mut pane = WorklistPane::new();
            pane.refresh(served);

            pane.table()
                .heads
                .iter()
                .map(|head| head.label.clone())
                .collect::<Vec<_>>()
        };

        let without = heads(&listing(&MIXED));
        let with = heads(&served(WORKLIST));

        assert_eq!(
            without,
            [
                "Status", "Priority", "Stream", "Ticket", "Title", "Owner", "PR", "Reviewer",
                "Frees", "Updated"
            ]
        );
        assert_eq!(
            with,
            [
                "Status", "Priority", "Stream", "Ticket", "Title", "Epic", "Owner", "PR",
                "Reviewer", "Frees", "Updated"
            ]
        );
    }

    #[test]
    fn decorators_add_columns_before_the_title_and_badges_after_it() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(DECORATED));

        let table = pane.table();

        let labels: Vec<_> = table.heads.iter().map(|head| head.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Status", "Priority", "Stream", "Ticket", "ci", "Title", "Owner", "PR", "Reviewer",
                "Frees", "Updated"
            ]
        );
        let decorated: Vec<_> = table
            .rows
            .iter()
            .filter(|row| !row.badges.is_empty())
            .map(|row| {
                let badges: Vec<_> = row
                    .badges
                    .iter()
                    .map(|badge| (badge.text.as_str(), badge.token))
                    .collect();

                (
                    row.line.spans[3].text.as_str(),
                    row.line.spans[4].text.as_str(),
                    badges,
                )
            })
            .collect();
        assert_eq!(
            decorated,
            [(
                "12",
                "pass",
                vec![("hot", Token::StatusFailed), ("docs", Token::Ink)]
            )]
        );
    }

    #[rstest]
    #[case::loading(None, "Loading tickets…")]
    #[case::empty(Some(Ok(r#"{"at":0,"rows":[],"notes":[]}"#)), "No tickets")]
    #[case::unreachable(
        Some(Err("no obd socket")),
        "! Server unavailable: no obd socket. Check that the server is running"
    )]
    fn a_list_with_no_rows_says_why(#[case] read: Option<Result<&str, &str>>, #[case] want: &str) {
        let mut pane = WorklistPane::new();
        if let Some(read) = read {
            pane.refresh(&Served(
                read.map(str::to_owned)
                    .map_err(|error| FetchError::Unavailable(error.to_owned())),
            ));
        }

        assert_eq!(texts(&pane.lines()), [want]);
    }

    #[rstest]
    #[case::mine(WorklistScope::Assigned, "No tickets assigned to you")]
    #[case::unassigned(WorklistScope::Unassigned, "No unassigned tickets")]
    #[case::all(WorklistScope::All, "No open tickets")]
    fn an_empty_scope_names_itself_once_read(#[case] scope: WorklistScope, #[case] want: &str) {
        let mut pane = WorklistPane::new();
        pane.choose_scope(scope);

        pane.refresh(&Served(Ok(r#"{"at":0,"rows":[],"notes":[]}"#.to_owned())));
        let unread = texts(&pane.lines());
        pane.refresh(&Served(Ok(r#"{"at":1,"rows":[],"notes":[]}"#.to_owned())));

        assert_eq!(
            (unread, texts(&pane.lines())),
            (vec!["Loading tickets…".to_owned()], vec![want.to_owned()])
        );
    }

    #[test]
    fn choosing_a_scope_drops_the_list_and_reads_that_view() {
        let mut pane = WorklistPane::new();
        pane.refresh(&Served(Ok(WORKLIST.to_owned())));

        let changed = pane.choose_scope(WorklistScope::All);

        assert_eq!(
            (changed, pane.view_key().path(), texts(&pane.lines())),
            (
                true,
                "/view/worklist?scope=all".to_owned(),
                vec!["Loading tickets…".to_owned()]
            )
        );
    }

    #[test]
    fn the_chips_count_the_chosen_project_and_all_suggests_nothing_to_pick_up() {
        let mut pane = WorklistPane::new();
        pane.refresh(&Served(Ok(WORKLIST.to_owned())));
        let counts = |pane: &WorklistPane| pane.chips().map(|state| state.count);
        let (everything, suggested) = (counts(&pane), pane.picks().is_some());

        pane.choose_project(Some("nowhere".to_owned()));
        let narrowed = counts(&pane);
        pane.choose_project(None);
        pane.choose_scope(WorklistScope::All);
        pane.refresh(&Served(Ok(WORKLIST.to_owned())));

        assert_eq!(
            (
                suggested,
                everything == [0; 8],
                narrowed,
                pane.picks().is_some()
            ),
            (true, false, [0; 8], false)
        );
    }

    #[test]
    fn a_chosen_project_keeps_only_its_tickets_and_names_itself_when_empty() {
        let mut pane = WorklistPane::new();
        pane.refresh(&Served(Ok(concat!(
            r#"{"at":1,"notes":[],"scope":"all","rows":["#,
            r#"{"repo":"app","id":"1","title":"mine","url":"u1","status":"todo","labels":[],"blockedBy":[],"updatedAt":""},"#,
            r#"{"repo":"web","id":"2","title":"other","url":"u2","status":"todo","labels":[],"blockedBy":[],"updatedAt":""}]}"#
        )
        .to_owned())));

        pane.choose_project(Some("web".to_owned()));
        let narrowed = texts(&pane.lines()).join("\n");
        pane.choose_project(Some("lib".to_owned()));

        assert_eq!(
            (
                narrowed.contains("other"),
                narrowed.contains("mine"),
                texts(&pane.lines()),
                pane.projects()
            ),
            (
                true,
                false,
                vec!["No open tickets in lib".to_owned()],
                ["app", "lib", "web"].map(str::to_owned).to_vec()
            )
        );
    }

    #[test]
    fn r_asks_for_a_refresh_once_and_the_list_says_how_old_it_is() {
        let mut pane = WorklistPane::new();
        pane.refresh(&listing(&MIXED));
        pane.set_now(60_000 + 3 * 60_000);

        press(&mut pane, &["r"]);

        assert_eq!([pane.take_refresh(), pane.take_refresh()], [true, false]);
        assert_eq!(
            texts(&pane.lines()).first().map(String::as_str),
            Some("read 3m ago")
        );
    }

    #[test]
    fn a_filter_that_leaves_nothing_says_so_and_clearing_it_brings_the_rows_back() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        let all = texts(&pane.lines());

        pane.set_filter("nothing-like-this");

        assert_eq!(
            texts(&pane.lines()).first().map(String::as_str),
            Some("No tickets match. Clear a filter to see more.")
        );

        pane.set_filter("");

        assert_eq!(texts(&pane.lines()), all);
    }

    #[test]
    fn jumping_moves_to_a_shown_ticket_and_says_when_it_is_hidden() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));

        pane.select_key("https://example.test/1");
        assert_eq!(pane.cursor(), 1);

        pane.set_filter("second");
        pane.select_key("app#1");

        assert_eq!(
            texts(&pane.lines()).first().map(String::as_str),
            Some("! That ticket is hidden by a filter or a fold")
        );

        pane.set_filter("");

        assert!(
            !texts(&pane.lines())
                .iter()
                .any(|line| line.starts_with('!'))
        );
    }

    #[test]
    fn chip_keys_toggle_and_the_slash_asks_for_the_filter_once() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));

        press(&mut pane, &["2", "/"]);

        assert_eq!(
            pane.chips().map(|state| state.on),
            [false, false, true, false, false, false, false, false]
        );
        assert_eq!(
            [pane.take_filter_focus(), pane.take_filter_focus()],
            [true, false]
        );
    }

    #[test]
    fn a_click_on_a_node_with_no_row_keeps_the_selection() {
        let mut pane = WorklistPane::new();
        pane.refresh(&listing(&MIXED));
        pane.pick_node(1);

        pane.pick_node(9);

        assert_eq!(pane.cursor(), 1);
    }

    #[test]
    fn o_opens_the_selected_ticket_and_a_click_past_the_end_stays_on_the_last() {
        let mut pane = WorklistPane::new();
        pane.refresh(&listing(&MIXED));
        pane.select(9);

        press(&mut pane, &["o"]);

        assert_eq!(pane.cursor(), 2);
        assert_eq!(
            pane.take_open(),
            Some(Goto::Url("https://example.test/1".to_owned()))
        );
        assert_eq!(pane.take_open(), None);
    }

    #[test]
    fn o_on_a_ticket_with_no_link_says_how_to_get_one() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(
            r#"{"at":0,"notes":[],"rows":[{"repo":"app","id":"7","title":"seven","url":"","status":"todo","labels":[],"blockedBy":[],"updatedAt":""}]}"#,
        ));

        press(&mut pane, &["o"]);

        assert_eq!(
            texts(&pane.table().above),
            ["! app#7 has no link: set project-management.url in overbridge.yml"]
        );
        assert_eq!(pane.take_open(), None);
    }

    #[test]
    fn x_asks_to_toggle_the_ticket_under_the_cursor() {
        let mut pane = WorklistPane::new();
        press(&mut pane, &["x"]);
        assert_eq!(pane.take_call(), None);

        pane.refresh(&served(WORKLIST));
        press(&mut pane, &["j", "x"]);

        assert_eq!(
            pane.take_call(),
            Some(silence_toggle_call("https://example.test/1"))
        );
        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn x_toggles_the_ticket_the_filter_leaves_under_the_cursor() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        pane.set_filter("second");

        press(&mut pane, &["x"]);

        assert_eq!(
            pane.take_call(),
            Some(silence_toggle_call("https://example.test/2"))
        );
    }

    #[test]
    fn a_silenced_ticket_is_marked_and_muted() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(RANKED));
        pane.set_grouping(Grouping::Flat);
        pane.set_show_blocked(true);

        let marked: Vec<bool> = pane
            .lines()
            .iter()
            .map(|line| {
                let muted = line.spans.iter().all(|span| span.token == Token::InkMuted);
                let marked = line
                    .spans
                    .iter()
                    .any(|span| span.mark == Some(Mark::Silenced));
                assert_eq!(muted, marked, "{}", line.text());

                marked
            })
            .collect();

        assert_eq!(marked, [false, true, false]);
    }

    #[test]
    fn a_refused_toggle_shows_until_one_goes_through() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        pane.set_grouping(Grouping::Flat);

        pane.posted(Err("no obd socket".to_owned()));
        assert_eq!(texts(&pane.lines())[0], "! no obd socket");

        pane.posted(Ok(()));
        assert_eq!(
            texts(&pane.lines())[0],
            "Working  P0  s1  2  second  epic  dee  #12, conflict  You, re-approve · 1 open"
        );
    }

    #[test]
    fn the_sort_key_reorders_by_ticket_and_the_cursor_follows_its_ticket() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        pane.set_grouping(Grouping::Flat);

        press(&mut pane, &["s", "s", "s"]);

        assert_eq!(
            texts(&pane.lines())[..2],
            [
                "Can start  s1  1  first  No one  1",
                "Working  P0  s1  2  second  epic  dee  #12, conflict  You, re-approve · 1 open"
            ]
        );
        assert_eq!(selected(&pane.lines()), [1]);
    }

    #[rstest]
    #[case::last(&["G"], [4])]
    #[case::first(&["G", "g"], [2])]
    fn g_and_shift_g_take_the_first_and_last_pr(#[case] keys: &[&str], #[case] want: [usize; 1]) {
        let mut pane = PrsPane::new();
        pane.refresh(&served(PRS), PrKind::Prs);
        pane.show_yours(true);

        press(&mut pane, keys);

        assert_eq!(selected(&pane.lines()), want);
    }

    #[rstest]
    #[case::last(&["G"], "1")]
    #[case::first(&["G", "g"], "2")]
    fn g_and_shift_g_take_the_first_and_last_ticket(#[case] keys: &[&str], #[case] want: &str) {
        let mut pane = grouped_pane();

        press(&mut pane, keys);

        let lines = pane.lines();
        let ids: Vec<&str> = lines
            .iter()
            .filter(|line| line.selected)
            .filter_map(|line| line.spans.iter().find(|span| span.text == want))
            .map(|span| span.text.as_str())
            .collect();
        assert_eq!(ids, [want], "{:?}", texts(&lines));
    }

    #[test]
    fn shift_g_takes_the_last_ticket_with_the_graph_on() {
        let mut pane = grouped_pane();
        press(&mut pane, &["v"]);
        let first = pane.selected_key();
        press(&mut pane, &["j", "j", "j", "j", "j", "j"]);
        let last = pane.selected_key();
        press(&mut pane, &["k", "k", "k", "k", "k", "k"]);

        press(&mut pane, &["G"]);

        assert_ne!(first, last);
        assert_eq!(pane.selected_key(), last);
    }

    fn stacked_pane() -> PrsPane {
        stack_of(&[])
    }

    fn stack_of(silenced: &[u64]) -> PrsPane {
        let row = |number: u64, branch: &str, base: &str| {
            json!({
                "repo": "app", "number": number, "title": "t", "url": format!("u{number}"),
                "author": "dev", "draft": false, "updatedAt": "", "branch": branch, "base": base,
                "silenced": silenced.contains(&number),
            })
        };
        let rows = [row(1, "a", "main"), row(2, "b", "a")];
        let body = json!({"kind": "prs", "at": 0, "rows": rows}).to_string();
        let mut pane = PrsPane::new();
        pane.refresh(&served(&body), PrKind::Prs);
        pane.show_yours(true);
        pane
    }

    #[test]
    fn space_opens_your_stack_and_closes_it_from_any_layer() {
        let mut pane = stacked_pane();
        let folded = [
            "reviews [prs]",
            "Ready to merge (1)",
            "▸ app#1 t  dev  +1 stacked",
        ];
        assert_eq!(texts(&pane.lines()), folded);

        press(&mut pane, &[" "]);
        assert_eq!(
            texts(&pane.lines()),
            [
                "reviews [prs]",
                "Ready to merge (2)",
                "▾ app#1 t  dev",
                "    app#2 t  dev"
            ]
        );

        press(&mut pane, &["j", " "]);
        assert_eq!(texts(&pane.lines()), folded);
        assert_eq!(selected(&pane.lines()), [2]);
    }

    #[test]
    fn x_on_a_half_silenced_stack_silences_the_rest_and_keeps_a_failure_shown() {
        let mut pane = stack_of(&[2]);
        assert!(
            pane.lines()[2]
                .spans
                .iter()
                .any(|span| span.mark == Some(Mark::Silenced))
        );

        press(&mut pane, &["x"]);
        let calls: Vec<ActionCall> = std::iter::from_fn(|| pane.take_call()).collect();
        assert_eq!(calls, [silence_toggle_call("u1")]);

        pane.posted(Err("disk full".to_owned()));
        pane.posted(Ok(String::new()));
        assert!(
            texts(&pane.lines())
                .iter()
                .any(|line| line.contains("disk full"))
        );
    }

    #[rstest]
    #[case::folded_silences_every_layer(&["x"], &["u1", "u2"])]
    #[case::an_open_layer_silences_itself(&[" ", "j", "x"], &["u2"])]
    fn x_silences_what_your_row_stands_for(#[case] keys: &[&str], #[case] want: &[&str]) {
        let mut pane = stacked_pane();

        press(&mut pane, keys);

        let calls: Vec<ActionCall> = std::iter::from_fn(|| pane.take_call()).collect();
        let want: Vec<ActionCall> = want.iter().map(|url| silence_toggle_call(url)).collect();
        assert_eq!(calls, want);
    }

    #[test]
    fn enter_opens_your_pr_and_r_asks_for_the_shown_list_again() {
        let mut pane = stacked_pane();

        press(&mut pane, &["enter", "r"]);

        assert_eq!(pane.take_open(), Some(Goto::Url("u1".to_owned())));
        assert_eq!(pane.take_refresh(), Some(PrKind::Prs));
    }

    #[test]
    fn your_pr_with_a_workspace_opens_there_and_draws_its_checks() {
        let mut pane = one_pr(&json!({"checkJobs": [
            {"name": "build", "state": "passed"},
            {"name": "test", "state": "failed"},
            {"name": "lint", "state": "running"},
        ]}));
        pane.set_homes(Homes::from([(("app".to_owned(), 1), "ws".to_owned())]));

        let card = pane.cards().remove(0).cards.remove(0);
        press(&mut pane, &["enter"]);

        let checks = card.checks.expect("checks");
        assert_eq!(
            (checks.passed, checks.pending, checks.failing.len()),
            (1, 1, 1)
        );
        assert_eq!(card.workspace.as_deref(), Some("ws"));
        assert_eq!(
            pane.take_open(),
            Some(Goto::WorkspaceOr("ws".to_owned(), "u1".to_owned()))
        );
    }

    fn one_pr(state: &Value) -> PrsPane {
        let mut row = json!({
            "repo": "app", "number": 1, "title": "t", "url": "u1",
            "author": "dev", "draft": false, "updatedAt": "", "head": "abc",
        });
        row.as_object_mut()
            .expect("a row")
            .extend(state.as_object().expect("a state").clone());
        let body = json!({"kind": "prs", "at": 0, "rows": [row]}).to_string();
        let mut pane = PrsPane::new();
        pane.refresh(&served(&body), PrKind::Prs);
        pane.show_yours(true);
        pane
    }

    #[rstest]
    #[case::update(json!({"mergeState": "BEHIND"}), "u", Action::PrUpdate, true)]
    #[case::rerun(json!({"ci": "failure"}), "R", Action::PrRerun, true)]
    #[case::ready(json!({"draft": true}), "y", Action::PrReady, true)]
    #[case::auto_on(json!({"ci": "pending"}), "A", Action::PrAuto, true)]
    #[case::auto_off(json!({"autoMerge": true}), "A", Action::PrNoAuto, true)]
    #[case::watch(json!({}), "w", Action::WatchToggle, false)]
    #[case::wake(json!({}), "W", Action::WatchWake, false)]
    fn a_row_key_acts_on_that_pr(
        #[case] state: Value,
        #[case] key: &str,
        #[case] action: Action,
        #[case] with_head: bool,
    ) {
        let mut pane = one_pr(&state);

        press(&mut pane, &[key]);

        let call = pane.take_call().expect("a call");
        assert_eq!(call.action, action);
        assert_eq!(call.args.get("ref"), Some(&json!("app#1")));
        assert_eq!(call.args.get("head").is_some(), with_head);
    }

    #[test]
    fn auto_merge_on_a_ready_pr_waits_for_the_merge_confirmation() {
        let mut pane = one_pr(&json!({}));

        press(&mut pane, &["A"]);

        assert_eq!(pane.take_call(), None);
        assert_eq!(
            pane.take_merge().map(|call| call.action),
            Some(Action::PrMerge)
        );
    }

    #[test]
    fn an_upper_stack_layer_does_not_merge() {
        let mut pane = stacked_pane();
        press(&mut pane, &[" ", "j", "m"]);

        assert_eq!(pane.take_merge(), None);
        assert!(
            texts(&pane.lines())
                .iter()
                .any(|line| line.contains("bottom of the stack"))
        );
    }

    #[test]
    fn a_merge_waits_for_the_shell_and_a_refused_key_says_why() {
        let mut pane = one_pr(&json!({}));

        press(&mut pane, &["m"]);
        let merge = pane.take_merge().map(|call| call.action);

        press(&mut pane, &["R"]);

        assert_eq!(merge, Some(Action::PrMerge));
        assert_eq!(pane.take_call(), None);
        assert!(
            texts(&pane.lines())
                .iter()
                .any(|line| line.contains("not for a PR that is ready to merge"))
        );
    }

    #[test]
    fn a_decorated_row_shows_its_fields_and_badges_and_the_list_its_note() {
        let body = json!({"kind": "prs", "at": 0, "columns": ["size"], "note": "decorator x: boom", "rows": [{
            "repo": "app", "number": 1, "title": "t", "url": "u1", "author": "dev", "draft": false,
            "updatedAt": "", "decor": {"fields": {"size": "XL"}, "badges": [{"text": "hot"}]},
        }]});
        let mut pane = PrsPane::new();
        pane.refresh(&served(&body.to_string()), PrKind::Prs);
        pane.show_yours(true);

        let lines = pane.lines();
        assert_eq!(
            texts(&lines),
            [
                "reviews [prs]",
                "! decorator x: boom",
                "Ready to merge (1)",
                "  app#1 t  dev  XL  hot",
            ]
        );
        assert_eq!(lines[1].failure(), Some("decorator x: boom"));
    }

    #[test]
    fn prs_group_by_stage_and_the_reviews_list_is_apart() {
        let mut pane = PrsPane::new();
        pane.refresh(&served(PRS), PrKind::Prs);
        pane.show_yours(true);

        assert_eq!(
            texts(&pane.lines()),
            [
                "reviews [prs]",
                "Ready to merge (1)",
                "  app#7 feat: x  dev",
                "Merge queue (1)",
                "  app#8 feat: x  dev"
            ]
        );
        press(&mut pane, &["j", "j", "j"]);
        assert_eq!(selected(&pane.lines()), [4]);

        pane.show_yours(false);
        assert_eq!(texts(&pane.lines()), ["[reviews] prs · sorted by status"]);
        assert!(pane.refresh(
            &served(r#"{"kind":"reviews","at":1,"rows":[]}"#),
            PrKind::Reviews
        ));
        assert_eq!(
            texts(&pane.lines()),
            ["[reviews] prs · sorted by status", "No PRs"]
        );
    }

    #[test]
    fn only_an_empty_reviews_read_is_nothing_to_review() {
        let empty = r#"{"kind":"reviews","at":1,"rows":[]}"#;
        let mut pane = PrsPane::new();
        let unread = pane.no_reviews();

        pane.refresh(&served(empty), PrKind::Reviews);
        let read = pane.no_reviews();
        pane.show_yours(true);
        let on_yours = pane.no_reviews();
        pane.show_yours(false);
        pane.refresh(&served(REVIEWS), PrKind::Reviews);
        let listed = pane.no_reviews();
        let noted = r#"{"kind":"reviews","at":2,"note":"decorator x: boom","rows":[]}"#;
        pane.refresh(&served(noted), PrKind::Reviews);

        assert_eq!(
            [unread, read, on_yours, listed, pane.no_reviews()],
            [false, true, false, false, false]
        );
    }

    #[test]
    fn only_the_selected_review_lists_its_change() {
        let change =
            r#""change":[{"repo":"acme/api","number":1,"url":"u1","order":1,"listed":false}]"#;
        let rows = format!(
            r#"{{"kind":"reviews","at":1,"rows":[
            {{"repo":"acme/app","number":7,"title":"a","url":"u7","author":"dev","draft":false,"updatedAt":"",{change}}},
            {{"repo":"acme/app","number":8,"title":"b","url":"u8","author":"dev","draft":false,"updatedAt":"",{change}}}
        ]}}"#
        );
        let mut pane = PrsPane::new();
        pane.refresh(&served(&rows), PrKind::Reviews);

        let headings = texts(&pane.lines())
            .iter()
            .filter(|line| line.trim() == "merge order")
            .count();

        assert_eq!(headings, 1);
    }

    #[test]
    fn only_a_ready_pr_that_is_neither_gated_nor_silenced_is_one_to_merge() {
        let row = |number: u64, extra: &str| {
            format!(
                r#"{{"repo":"app","number":{number},"title":"t","url":"u","author":"me","draft":false,"updatedAt":"2026-01-04T00:00:00Z"{extra}}}"#
            )
        };
        let rows = format!(
            r#"{{"kind":"prs","at":1,"rows":[{},{},{},{}]}}"#,
            row(1, ""),
            row(2, r#","gated":true"#),
            row(3, r#","silenced":true"#),
            row(4, r#","ci":"failure""#)
        );
        let mut pane = PrsPane::new();
        pane.refresh(&served(&rows), PrKind::Prs);

        let ready: Vec<u64> = pane.ready_to_merge().map(|pr| pr.number).collect();
        let gated: Vec<u64> = pane.gated().map(|pr| pr.number).collect();

        assert_eq!((ready, gated), (vec![1], vec![2]));
    }

    #[test]
    fn the_reviews_list_counts_what_waits_on_you_and_says_when_no_agent_reads() {
        let mut pane = PrsPane::new();
        pane.refresh(&served(REVIEWS), PrKind::Reviews);

        assert_eq!(pane.waiting(), 1);
        assert_eq!(
            texts(&pane.lines()),
            [
                "[reviews] prs · sorted by status",
                "review-env is off: no agent reads these",
                "Ready to review (1)",
                "  acme/app#7 feat: seven",
                "    dev · CI passed · Copilot reviewed · 3 threads",
                "Agent reviewing (1)",
                "  acme/app#9 feat: nine",
                "    dev",
                "Silenced (1)",
            ]
        );
    }

    #[test]
    fn searching_reviews_by_workspace_name_finds_the_pull_request_it_reviews() {
        let mut pane = PrsPane::new();
        pane.refresh(&served(REVIEWS), PrKind::Reviews);

        pane.search("review-9");
        let found: Vec<String> = pane
            .cards()
            .into_iter()
            .flat_map(|section| section.cards)
            .map(|card| card.url)
            .collect();

        assert_eq!(found, ["u9"]);
    }

    #[test]
    fn a_folded_section_is_one_stop_that_space_opens_and_folds_again() {
        let mut pane = PrsPane::new();
        pane.refresh(&served(REVIEWS), PrKind::Reviews);
        let silenced = |pane: &PrsPane| {
            pane.cards()
                .into_iter()
                .next_back()
                .map(|section| (section.open, section.ringed, section.cards.len()))
        };

        press(&mut pane, &["G"]);
        assert_eq!(silenced(&pane), Some((false, true, 0)));
        press(&mut pane, &[" "]);
        assert_eq!(silenced(&pane), Some((true, false, 1)));
        press(&mut pane, &[" "]);
        assert_eq!(silenced(&pane), Some((false, true, 0)));
    }

    #[rstest]
    #[case::title("nine", &["acme/app#9"])]
    #[case::number("app#8", &["acme/app#8"])]
    #[case::nothing("zzz", &[])]
    fn a_search_lists_what_it_finds_with_every_section_open(
        #[case] typed: &str,
        #[case] want: &[&str],
    ) {
        let mut pane = PrsPane::new();
        pane.refresh(&served(REVIEWS), PrKind::Reviews);

        pane.search(typed);

        let found: Vec<String> = pane
            .cards()
            .into_iter()
            .flat_map(|section| section.cards)
            .map(|card| card.reference)
            .collect();
        assert_eq!(found, want);
    }

    #[test]
    fn your_prs_ignore_the_reviews_search_and_say_when_the_checks_were_cut() {
        let row = r#"{"repo":"app","number":1,"title":"one","url":"u1","author":"me","draft":false,"updatedAt":"","checksCut":true,"checkJobs":[{"name":"test","state":"passed"}]}"#;
        let body = format!(r#"{{"kind":"prs","at":1,"rows":[{row}]}}"#);
        let mut pane = PrsPane::new();
        pane.refresh(&served(&body), PrKind::Prs);
        pane.search("zzz");
        pane.show_yours(true);

        let cut: Vec<bool> = pane
            .cards()
            .into_iter()
            .flat_map(|section| section.cards)
            .map(|card| card.checks_cut)
            .collect();

        assert_eq!(cut, [true]);
    }

    #[test]
    fn a_menu_choice_acts_on_its_own_row() {
        let mut pane = PrsPane::new();
        pane.refresh(&served(REVIEWS), PrKind::Reviews);
        let url = pane.cards()[1].cards[0].url.clone();

        let offered = pane.choices(&url);
        pane.choose(&url, RowChoice::Silence);

        assert!(offered.contains(&RowChoice::Silence) && offered.contains(&RowChoice::Open));
        assert_eq!(pane.take_call(), Some(silence_toggle_call(&url)));
    }

    #[test]
    fn a_review_row_silences_opens_on_github_and_opens_its_workspace() {
        let mut pane = PrsPane::new();
        pane.refresh(&served(REVIEWS), PrKind::Reviews);

        press(&mut pane, &["enter"]);
        assert_eq!(pane.take_open(), None);
        assert!(texts(&pane.lines())[1].starts_with("! This PR has no review workspace"));

        press(&mut pane, &["o", "x"]);
        assert_eq!(pane.take_open(), Some(Goto::Url("u7".to_owned())));
        assert_eq!(pane.take_call(), Some(silence_toggle_call("u7")));

        press(&mut pane, &["j", "enter"]);
        assert_eq!(
            pane.take_open(),
            Some(Goto::Workspace("review-9".to_owned()))
        );
    }

    const REVIEWS: &str = r#"{"kind":"reviews","at":1,"reviewEnv":false,"rows":[
        {"repo":"acme/app","number":7,"title":"feat: seven","url":"u7","author":"dev","draft":false,"updatedAt":"2026-01-01T00:00:00Z","ci":"success","humanThreads":2,"botThreads":1,"bots":[{"name":"Copilot","state":"reviewed"}]},
        {"repo":"acme/app","number":8,"title":"feat: eight","url":"u8","author":"dev","draft":false,"updatedAt":"2026-01-01T00:00:00Z","via":"acme/core","silenced":true},
        {"repo":"acme/app","number":9,"title":"feat: nine","url":"u9","author":"dev","draft":false,"updatedAt":"2026-01-01T00:00:00Z","review":{"ws":"review-9","status":"preparing","kept":0,"held":0}}
    ]}"#;

    #[test]
    fn a_pr_address_is_found_under_the_repo_name_with_or_without_its_owner() {
        let mut pane = PrsPane::new();
        pane.refresh(
            &served(&PRS.replace(r#""repo": "app""#, r#""repo": "acme/app""#)),
            PrKind::Prs,
        );

        assert!(pane.url_of("app", 7).is_some());
        assert_eq!(pane.url_of("pp", 7), None);
    }

    fn startable(repos: &[&str]) -> WorklistPane {
        let row = serde_json::json!({
            "repo": repos[0], "repos": repos, "id": "7", "title": "t", "url": "u7",
            "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "",
        });
        let body = serde_json::json!({ "at": 0, "notes": [], "rows": [row] }).to_string();
        let mut pane = WorklistPane::new();
        pane.refresh(&served(&body));

        pane
    }

    fn above(pane: &WorklistPane) -> Vec<String> {
        texts(&pane.table().above)
    }

    #[rstest]
    #[case::only_repo(&["app"], &["n"], Some("app"))]
    #[case::second_of_two(&["app", "web"], &["n", "2"], Some("web"))]
    #[case::unknown_digit_keeps_asking(&["app", "web"], &["n", "9", "1"], Some("app"))]
    #[case::waiting_for_the_pick(&["app", "web"], &["n"], None)]
    #[case::cancelled(&["app", "web"], &["n", "escape", "1"], None)]
    fn n_starts_the_ticket_in_the_repo_picked(
        #[case] repos: &[&str],
        #[case] keys: &[&str],
        #[case] repo: Option<&str>,
    ) {
        let mut pane = startable(repos);

        press(&mut pane, keys);

        assert_eq!(pane.take_call(), repo.map(|repo| start_call(repo, "7")));
    }

    #[test]
    fn several_repos_are_offered_by_number() {
        let mut pane = startable(&["app", "web"]);

        press(&mut pane, &["n"]);

        assert_eq!(above(&pane), ["Start app#7 in: 1 app  2 web"]);
    }

    #[test]
    fn jumping_to_another_ticket_drops_the_pending_repo_pick() {
        let mut pane = startable(&["app", "web"]);
        press(&mut pane, &["n"]);
        let picked = pane.selected_key().expect("a selection");
        let (_, key) = picked.split_once('|').expect("repo then link");

        pane.select_key(key);
        press(&mut pane, &["1"]);

        assert_eq!(pane.take_call(), None);
    }

    #[rstest]
    #[case::ticket_no_longer_listed(true)]
    #[case::tab_left(false)]
    fn a_pick_that_went_stale_starts_nothing(#[case] unlisted: bool) {
        let mut pane = startable(&["app", "web"]);
        press(&mut pane, &["n"]);

        if unlisted {
            let body = serde_json::json!({ "at": 0, "notes": [], "rows": [] }).to_string();
            pane.refresh(&served(&body));
        } else {
            pane.cancel_pick();
        }
        press(&mut pane, &["1"]);

        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn a_start_in_flight_shows_and_is_not_sent_twice() {
        let mut pane = startable(&["app"]);
        press(&mut pane, &["n"]);
        pane.take_call();

        press(&mut pane, &["n"]);

        assert_eq!(pane.take_call(), None);
        assert_eq!(above(&pane), ["Starting app#7 in app…"]);
        assert_eq!(
            pane.detail().map(|detail| detail.start),
            Some(vec![StartButton {
                repo: "app".to_owned(),
                label: "Starting…".to_owned(),
                starting: true,
            }])
        );
    }

    #[test]
    fn a_started_loop_shows_only_what_it_warns_of() {
        let mut pane = startable(&["app"]);

        pane.looped(Ok(
            "armada loop: 1 items, 1 at once\nwatch is off\n".to_owned()
        ));
        let warned = above(&pane);
        pane.looped(Ok("armada loop: 1 items, 1 at once\n".to_owned()));

        assert_eq!(
            (warned, above(&pane)),
            (vec!["! watch is off".to_owned()], Vec::<String>::new())
        );
    }

    #[test]
    fn a_refused_start_says_why_until_it_is_tried_again() {
        let mut pane = startable(&["app"]);
        press(&mut pane, &["n"]);
        pane.take_call();

        pane.started("app", "7", Err("branch claimed\nby w2".to_owned()));
        let why = "! Could not start app#7 in app: branch claimed by w2";
        assert_eq!(above(&pane), [why]);
        let panel = pane.detail().map_or_default(|detail| detail.lines);
        assert_eq!(panel.last().map(|line| line.span.text.as_str()), Some(why));

        press(&mut pane, &["n"]);
        assert_eq!(pane.take_call(), Some(start_call("app", "7")));
        pane.started("app", "7", Ok(()));
        assert_eq!(above(&pane), Vec::<String>::new());
    }

    #[test]
    fn a_panel_button_starts_in_its_own_repo() {
        let mut pane = startable(&["app", "web"]);
        let labels: Vec<_> = pane
            .detail()
            .map_or_default(|detail| detail.start.into_iter().map(|offer| offer.label).collect());

        pane.start_in("web");

        assert_eq!(labels, ["Start loop in app", "Start loop in web"]);
        assert_eq!(pane.take_call(), Some(start_call("web", "7")));
    }

    #[test]
    fn a_failed_read_keeps_the_rows_under_an_error_line() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        let shown = texts(&pane.lines());

        pane.refresh(&Served(Err(FetchError::Unavailable("gone".to_owned()))));

        let mut expected =
            vec!["! Server unavailable: gone. Check that the server is running".to_owned()];
        expected.extend(shown);
        assert_eq!(texts(&pane.lines()), expected);
    }
}
