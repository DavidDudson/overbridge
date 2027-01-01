//! Pure, so bindings are tested without a window.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use ob_gui_api::{
    Action, ArmadaHead, Card, Command, Key, Listing, Modifiers, Row, Target, WORKSPACE_LIST,
    Workspaces, key_name, resolve,
};
use ob_gui_views::{
    ActionCall, Query, Ready, icebox_call, kill_call, relaunch_call, rows, start_call, thaw_call,
};
use ob_proto::gui::{Armadas, Restore, RowDecor, Sidebar, Top, WorkRow, Worklist};

use ob_state::REVIEWS;

use crate::armadas;
use crate::card_menu::held_word;
use crate::layout::Column;
use crate::more_menu::{More, item_url};
use crate::pr_header::HeaderAction;
use crate::screens::Screen;
use crate::sidebar::{self, Arrangement, Decorations, ListSort};
use crate::workspace_list::{self, ListState, Shown};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The state already changed.
    Idle,
    Opened,
    Quit,
    Remove(String),
    /// Ask for a work item to start.
    StartItem,
    /// Its `<repo>/<id>` key.
    Press(String),
    Tab(String),
    /// Show the workspace's browser beside the agent, or give its side back.
    Browser,
    Act(ActionCall),
    Notice(String),
    Link(String),
    Editor(String),
    PullRequest(String),
    More,
    Menu(More),
    Header(HeaderAction),
    Diff,
    Shell,
    /// The keyboard goes to the workspace list's search field.
    Search,
    /// A key only the workspace's top menu can name.
    TopKey {
        ws: String,
        key: String,
    },
}

pub(crate) const OPEN_PALETTE: &str = "ctrl-k";

/// Ctrl+K everywhere, and Cmd+K on macOS: Super is the window manager's elsewhere.
/// Whether `bindings.gui` takes the pressed chord.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chord {
    Free,
    Bound,
}

/// A `bindings.gui` entry on Cmd+K keeps it, which only a release before the next major accepts.
pub(crate) fn opens_palette(key: &str, macos: bool, chord: Chord) -> bool {
    key == OPEN_PALETTE || (macos && key == "super-k" && chord == Chord::Free)
}

/// Keys that walk the visited tabs: key, whether it goes forward, shortcuts sheet text.
pub(crate) const HISTORY_KEYS: [(&str, bool, &str); 2] = [
    ("h", false, "Back through the tabs visited"),
    ("l", true, "Forward through the tabs visited"),
];

/// From `[keys] leader`, as `OB_GUI_LEADER` names it (`ctrl-space`, `alt-x`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Leader {
    modifier: Modifiers,
    key: String,
}

impl Leader {
    /// As the keymap writes it, such as `ctrl-space`.
    pub(crate) fn name(&self) -> String {
        let modifier = if self.modifier == Modifiers::CTRL {
            "ctrl"
        } else {
            "alt"
        };

        format!("{modifier}-{}", self.key)
    }

    /// None for `off`, an empty value or anything else that is not a modifier and a key.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let (modifier, key) = text.trim().split_once('-')?;
        let modifier = match modifier {
            "ctrl" => Modifiers::CTRL,
            "alt" => Modifiers::ALT,
            _ => return None,
        };

        (!key.is_empty()).then(|| Self {
            modifier,
            key: key.to_owned(),
        })
    }

    fn matches(&self, key: &Key) -> bool {
        key.name == self.key && key.modifiers == self.modifier
    }
}

pub(crate) const TOGGLE_SIDEBAR_COMMAND: &str = "window:sidebar";

/// After the leader, toggles the sidebar; takes precedence over the top panel buttons.
pub(crate) const TOGGLE_SIDEBAR_KEY: &str = "s";

/// The palette's toggle of the browser side.
pub(crate) const TOGGLE_BROWSER_COMMAND: &str = "browser.toggle";
/// After the leader, shows or hides the browser side; takes precedence over the top panel buttons.
pub(crate) const TOGGLE_BROWSER_KEY: &str = "b";

pub(crate) const MORE_COMMAND: &str = "window:more";

pub(crate) const MORE_KEY: &str = ".";

pub(crate) const DIFF_KEY: &str = "D";
pub(crate) const SHELL_KEY: &str = "t";
pub(crate) const CLEAN_UP_KEY: &str = "C";
pub(crate) const SHARED_LINK_KEYS: [&str; 2] = ["i", "w"];
/// A moved cursor shows the hover card of its card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Peek {
    Off,
    OnCursor,
}

impl Peek {
    const fn after(action: Action) -> Self {
        if action.step().is_some() {
            Self::OnCursor
        } else {
            Self::Off
        }
    }
}

/// Each is offered on its number key.
const SUGGESTED: usize = 3;

/// A second `d` within this of the first kills.
const KILL_ARM: Duration = Duration::from_secs(5);

pub(crate) struct Controller {
    workspaces: Workspaces,
    latest: Vec<Card>,
    /// So a notice tells only a change.
    /// The hovered card as it was on entry, so it keeps its place until the pointer leaves.
    held: Option<Card>,
    peek: Peek,
    held_decor: Option<RowDecor>,
    /// The armada the held card was listed under.
    held_armada: Option<String>,
    /// As the server listed them; `arrange` orders them.
    armadas: Vec<ArmadaHead>,
    arrangement: Arrangement,
    decorations: Decorations,
    compact: bool,
    commands: Vec<Command>,
    buttons: Vec<Command>,
    /// Any other key disarms it.
    armed_kill: Option<(String, Instant)>,
    /// Times the kill's second press.
    clock: fn() -> Instant,
    leader: Option<Leader>,
    awaiting_button: bool,
    /// The choice on Fleet, kept while another screen is shown.
    column: Column,
    screen: Screen,
    /// Overrides `column` on every screen but Fleet.
    away: Option<Column>,
    /// The armada whose head was last clicked.
    picked_armada: Option<String>,
    /// None once the server has attached every agent.
    restore: Option<Restore>,
    needs_you: BTreeSet<String>,
    /// The work list's top items ready to start.
    suggested: Vec<WorkRow>,
    /// A key that a pane leaves reaches `press` too, so this says whether the list has the keyboard.
    list_keyboard: bool,
}

const fn listing_of(screen: Screen) -> Listing {
    match screen {
        Screen::Fleet | Screen::Armada => Listing::Own,
        Screen::Reviews => Listing::Reviews,
        Screen::Orchestrator => Listing::All,
        Screen::Work
        | Screen::Prs
        | Screen::Repos
        | Screen::Running
        | Screen::Checks
        | Screen::Finished
        | Screen::Audit
        | Screen::Perf => Listing::Nothing,
    }
}

/// The list as the window opens, on Fleet.
fn fleet(mut workspaces: Workspaces) -> Workspaces {
    workspaces.set_listing(listing_of(Screen::Fleet));
    workspaces
}

impl Controller {
    pub(crate) fn new(workspaces: Workspaces, commands: Vec<Command>) -> Self {
        Self {
            workspaces: fleet(
                sidebar::first_open()
                    .chain([REVIEWS])
                    .fold(workspaces, Workspaces::with_open),
            ),
            latest: Vec::new(),
            held: None,
            peek: Peek::Off,
            held_decor: None,
            held_armada: None,
            armadas: Vec::new(),
            arrangement: Arrangement::default(),
            decorations: Decorations::default(),
            compact: false,
            commands,
            buttons: Vec::new(),
            armed_kill: None,
            clock: Instant::now,
            leader: None,
            awaiting_button: false,
            column: Column::List,
            screen: Screen::Fleet,
            away: None,
            picked_armada: None,
            restore: None,
            needs_you: BTreeSet::new(),
            suggested: Vec::new(),
            list_keyboard: true,
        }
    }

    /// None leaves the buttons to the palette.
    pub(crate) fn with_leader(mut self, leader: Option<Leader>) -> Self {
        self.leader = leader;
        self
    }

    pub(crate) fn leader_name(&self) -> Option<String> {
        self.leader.as_ref().map(Leader::name)
    }

    /// The list is not drawn: a rail stands for it, or nothing does.
    pub(crate) fn collapsed(&self) -> bool {
        self.column_shown() != Column::List
    }

    /// Moves the list's cursor to the workspace; false when it is not listed.
    pub(crate) fn point_at(&mut self, ws: &str) -> bool {
        self.workspaces.point_at(ws)
    }

    /// Whether `key` acts on the workspace under the cursor.
    pub(crate) fn acts_on_selected(key: &Key) -> bool {
        matches!(
            resolve(&WORKSPACE_LIST, &key_name(key)),
            Some(
                Action::Enter
                    | Action::Item
                    | Action::Edit
                    | Action::Open
                    | Action::Restart
                    | Action::Delete
                    | Action::Dismiss
                    | Action::Freeze
            )
        )
    }

    /// `point_at` that first opens the Reviews block when the workspace is folded away in it.
    pub(crate) fn reveal_review(&mut self, ws: &str) -> bool {
        if self.point_at(ws) {
            return true;
        }
        let folded =
            self.workspaces.rows().iter().any(
                |row| matches!(row, Row::Head { block, open: false, .. } if *block == REVIEWS),
            );
        if !folded {
            return false;
        }
        self.toggle_block(REVIEWS);
        let shown = self.point_at(ws);
        if !shown {
            self.toggle_block(REVIEWS);
        }
        shown
    }

    /// True when it only brought the collapsed review list back: a PR key must never act on a row
    /// that is not drawn.
    pub(crate) fn expand_reviews(&mut self) -> bool {
        let hidden = self.screen == Screen::Reviews && self.collapsed();
        if hidden {
            self.toggle_sidebar();
        }
        hidden
    }

    pub(crate) const fn screen(&self) -> Screen {
        self.screen
    }

    pub(crate) fn column_shown(&self) -> Column {
        self.away.unwrap_or(self.column)
    }

    const fn set_column(&mut self, column: Column) {
        match self.away {
            Some(_) => self.away = Some(column),
            None => self.column = column,
        }
    }

    /// Fleet keeps its choice, Reviews and Armada start their lists open; every other screen hides the sidebar.
    pub(crate) fn enter_screen(&mut self, screen: Screen) {
        if screen == self.screen {
            return;
        }
        self.screen = screen;
        self.workspaces.set_listing(listing_of(screen));
        self.away = match screen {
            Screen::Fleet => None,
            Screen::Reviews | Screen::Armada => Some(Column::List),
            Screen::Orchestrator
            | Screen::Work
            | Screen::Prs
            | Screen::Repos
            | Screen::Running
            | Screen::Checks
            | Screen::Finished
            | Screen::Audit
            | Screen::Perf => Some(Column::Hidden),
        };
        if self.collapsed() {
            self.leave_list();
        }
    }

    /// The workspace whose PR, ticket and turns panels the screen draws.
    pub(crate) fn panel_workspace(&self) -> Option<&str> {
        match self.screen {
            Screen::Fleet | Screen::Reviews => self.workspaces.focused_listed(),
            Screen::Orchestrator
            | Screen::Work
            | Screen::Prs
            | Screen::Repos
            | Screen::Running
            | Screen::Checks
            | Screen::Finished
            | Screen::Audit
            | Screen::Perf
            | Screen::Armada => None,
        }
    }

    /// Picking Fleet or Reviews leaves a focus that belongs to the other.
    pub(crate) fn turn_to(&mut self, screen: Screen) {
        if matches!(screen, Screen::Fleet | Screen::Reviews) {
            self.workspaces.turn_to(listing_of(screen));
        }
    }

    /// See [`Workspaces::open_own`].
    pub(crate) fn open_own<'a>(
        &mut self,
        wanted: impl IntoIterator<Item = &'a str>,
        passed_over: Option<&str>,
    ) {
        self.workspaces.open_own(wanted, passed_over);
    }
    fn leave_list(&mut self) {
        self.release();
        // A click can leave the list between the leader chord and its button key.
        self.awaiting_button = false;
        self.peek = Peek::Off;
    }

    pub(crate) const fn awaiting_button(&self) -> bool {
        self.awaiting_button
    }

    /// Does nothing on a screen that hides the sidebar.
    pub(crate) fn toggle_sidebar(&mut self) {
        let next = match self.column_shown() {
            Column::List => Column::Rail,
            Column::Rail => Column::List,
            Column::Hidden => return,
        };
        self.leave_list();
        self.set_column(next);
    }

    /// Must reach the controller before a terminal pane sees the keys. None when `key` is not part of a chord.
    pub(crate) fn leader_press(&mut self, key: &Key) -> Option<Outcome> {
        // Every key passes here before `press`, so the kill key must stay armed.
        if self.awaiting_button || resolve(&WORKSPACE_LIST, &key_name(key)) != Some(Action::Delete)
        {
            self.armed_kill = None;
        }
        if self.awaiting_button {
            self.awaiting_button = false;
            let name = key_name(key);
            if name == TOGGLE_BROWSER_KEY {
                return Some(Outcome::Browser);
            }
            if name == TOGGLE_SIDEBAR_KEY {
                self.toggle_sidebar();

                return Some(Outcome::Idle);
            }
            if name == MORE_KEY {
                return Some(Outcome::More);
            }

            return Some(self.button_key(name));
        }
        if self
            .leader
            .as_ref()
            .is_some_and(|leader| leader.matches(key))
        {
            self.awaiting_button = true;

            return Some(Outcome::Notice("leader: waiting for a button".to_owned()));
        }

        None
    }

    fn button_key(&self, name: String) -> Outcome {
        if name == "escape" {
            return Outcome::Idle;
        }
        let Some(ws) = self.panel_workspace().map(str::to_owned) else {
            return Outcome::Notice(format!("Leader {name}: no workspace is open"));
        };
        if SHARED_LINK_KEYS.contains(&name.as_str()) {
            return Outcome::TopKey { ws, key: name };
        }
        if let Some(action) = HeaderAction::of_leader_key(&name) {
            return Outcome::Header(action);
        }
        if let Some(more) = More::of_leader_key(&name) {
            return Outcome::Menu(more);
        }
        match name.as_str() {
            DIFF_KEY => Outcome::Diff,
            SHELL_KEY => Outcome::Shell,
            CLEAN_UP_KEY => Outcome::Menu(More::CleanUp),
            _ if name.chars().count() == 1 => Outcome::TopKey { ws, key: name },
            _ => Outcome::Notice(format!("Leader {name}: no action")),
        }
    }

    /// History keys do nothing while the list lacks the keyboard.
    pub(crate) const fn set_list_keyboard(&mut self, has: bool) {
        self.list_keyboard = has;
    }

    pub(crate) const fn workspaces(&self) -> &Workspaces {
        &self.workspaces
    }

    pub(crate) const fn arrangement(&self) -> &Arrangement {
        &self.arrangement
    }

    pub(crate) const fn compact(&self) -> bool {
        self.compact
    }

    fn arrange(&mut self) {
        let (cards, armadas) = self.arranged();

        self.workspaces.replace_listed(cards, armadas);
    }

    fn arranged(&self) -> (Vec<Card>, Vec<ArmadaHead>) {
        let held = self.held.as_ref();
        let decor = held.map(|card| self.decorations.holding(&card.ws, self.held_decor.clone()));

        let kept =
            held.map(|card| armadas::holding(&self.armadas, &card.ws, self.held_armada.as_deref()));

        armadas::listed(
            self.latest.clone(),
            held,
            &self.arrangement,
            decor.as_ref().unwrap_or(&self.decorations),
            kept.as_deref().unwrap_or(&self.armadas),
        )
    }

    /// A body that is not the armadas view leaves the heads as they were. Returns whether any head changed.
    pub(crate) fn apply_armadas(&mut self, body: &str) -> bool {
        let Ok(view) = serde_json::from_str::<Armadas>(body) else {
            return false;
        };
        let found = armadas::heads(&view);
        let changed = found != self.armadas;

        if changed {
            self.armadas = found;
            self.arrange();
        }
        changed
    }

    pub(crate) fn toggle_armada(&mut self, name: &str) {
        self.release();
        self.workspaces.toggle_armada(name);
    }

    /// A click on an armada's head, while the Armada screen last showed `shown`. Opens a folded one. False
    /// when it only folded the armada clicked last, so the click stays on this screen.
    pub(crate) fn pick_armada(&mut self, name: &str, shown: Option<&str>) -> bool {
        let again = self.picked_armada.as_deref() == Some(name) && shown == Some(name);
        let open = self.workspaces.armada_is_open(name);
        if again || !open {
            self.toggle_armada(name);
        }
        self.picked_armada = Some(name.to_owned());
        !(again && open)
    }

    /// Falls back to the default sort or the state blocks when the shown decorator gives nothing any more.
    fn drop_unoffered(&mut self) {
        if matches!(&self.arrangement.sort, ListSort::Decor(id) if !self.decorations.sorts().contains(id))
        {
            self.arrangement.sort = ListSort::default();
        }
        if matches!(&self.arrangement.grouping, Some(id) if !self.decorations.groups().contains(id))
        {
            self.group_by(None);
        }
    }

    fn group_by(&mut self, grouping: Option<String>) {
        let grouped = grouping.is_some();

        // a held card keeps its block, which names a head of the view left
        self.held = None;
        self.arrangement.grouping = grouping;
        let (cards, armadas) = self.arranged();
        self.workspaces.regroup(cards, armadas, grouped);
    }

    /// Each decorator that gave a group, then the state blocks again.
    fn cycle_grouping(&mut self) {
        let ids = self.decorations.groups();
        let at = self.arrangement.grouping.as_ref().map_or(0, |id| {
            ids.iter()
                .position(|each| each == id)
                .map_or(ids.len(), |found| found.saturating_add(1))
        });

        // with no decorator giving groups there is no view to switch to
        if !ids.is_empty() {
            self.group_by(ids.get(at).cloned());
        }
    }

    /// Lets the held card move to where the server last put it.
    pub(crate) fn release(&mut self) {
        if self.held.take().is_some() {
            self.arrange();
        }
    }

    /// Returns whether to redraw.
    pub(crate) fn hover(&mut self, ws: &str, over: bool) -> bool {
        let holding = self.held.as_ref().is_some_and(|held| held.ws == ws);
        if over == holding {
            return false;
        }
        self.peek = Peek::Off;

        if over {
            self.held = self
                .workspaces
                .cards()
                .iter()
                .find(|card| card.ws == ws)
                .cloned();
            self.held_decor = self.decorations.row(ws).cloned();
            self.held_armada = self
                .workspaces
                .armadas()
                .iter()
                .find(|head| head.members.contains(ws))
                .map(|head| head.name.clone());
        } else {
            self.held = None;
        }
        self.arrange();

        true
    }

    /// The cursor shows no hover card until it moves again.
    pub(crate) const fn stop_peeking(&mut self) {
        self.peek = Peek::Off;
    }

    /// The card the cursor just moved to, while the list has the `keyboard`.
    pub(crate) fn peek(&self, keyboard: bool) -> Option<&str> {
        self.workspaces
            .selected()
            .filter(|_| keyboard && self.peek == Peek::OnCursor)
            .map(|card| card.ws.as_str())
    }

    pub(crate) fn reveal(&mut self, ws: &str) {
        self.workspaces.reveal(ws);
    }

    pub(crate) fn toggle_block(&mut self, block: &str) {
        self.release();
        self.workspaces.toggle_block(block);
    }

    /// A body that is not a sidebar leaves the list as it was and says why. Tabs of gone workspaces close. Returns whether any
    /// card or server fact changed.
    pub(crate) fn apply_sidebar(&mut self, body: &str) -> Result<bool, String> {
        let sidebar: Sidebar = serde_json::from_str(body).map_err(|error| error.to_string())?;
        let server = sidebar::server_facts(&sidebar);
        let moved = server != *self.workspaces.server();
        self.workspaces.set_server(server);
        let cards = sidebar::cards(&sidebar, None);
        let decorations = Decorations::of(&sidebar);
        let changed = moved
            || cards != self.latest
            || decorations != self.decorations
            || sidebar.restore != self.restore;
        self.restore.clone_from(&sidebar.restore);
        self.needs_you = sidebar::needs_you(&sidebar);
        self.latest = cards;
        self.decorations = decorations;
        self.drop_unoffered();
        let latest = &self.latest;
        self.held
            .take_if(|held| !latest.iter().any(|card| card.ws == held.ws));
        self.arrange();

        Ok(changed)
    }

    pub(crate) const fn needs_you(&self) -> &BTreeSet<String> {
        &self.needs_you
    }

    pub(crate) const fn restore(&self) -> Option<&Restore> {
        self.restore.as_ref()
    }

    pub(crate) fn suggested(&self) -> &[WorkRow] {
        &self.suggested
    }

    /// A body that is not a work list changes nothing.
    pub(crate) fn apply_worklist(&mut self, body: &str) -> bool {
        let Ok(list) = serde_json::from_str::<Worklist>(body) else {
            return false;
        };
        let suggested: Vec<WorkRow> = rows(&list, &Query::default())
            .into_iter()
            .filter(|row| row.ready == Ready::Yes)
            .take(SUGGESTED)
            .map(|row| row.work.clone())
            .collect();
        let changed = suggested != self.suggested;
        self.suggested = suggested;

        changed
    }

    /// Only while the suggestions are on screen.
    pub(crate) fn start_suggested(&self, key: &Key, list: &ListState) -> Option<Outcome> {
        let empty = self.workspaces.cards().is_empty();
        if workspace_list::shown(list, empty, self.restore()) != Some(Shown::NoWorkspaces) {
            return None;
        }
        let number: usize = key_name(key).parse().ok()?;
        let item = self.suggested.get(number.checked_sub(1)?)?;

        Some(Outcome::Act(start_call(&item.repo, &item.id)))
    }

    /// False when it is gone.
    pub(crate) fn open_workspace(&mut self, ws: &str) -> bool {
        self.workspaces.open(ws).is_some()
    }

    /// A body that is not a top view leaves the buttons as they were.
    pub(crate) fn apply_top(&mut self, body: &str) -> Result<(), String> {
        let top: Top = serde_json::from_str(body).map_err(|error| error.to_string())?;
        self.buttons = sidebar::buttons(&top);

        Ok(())
    }

    pub(crate) fn cycle_tab(&mut self, forward: bool) {
        self.workspaces.cycle_tab(forward);
    }

    pub(crate) fn close_tab(&mut self) {
        self.workspaces.close_focused();
    }

    pub(crate) fn open_next_waiting(&mut self) {
        self.workspaces.open_next_waiting();
    }

    /// `index` is 0-based.
    pub(crate) fn goto_workspace(&mut self, index: usize) {
        self.workspaces.open_at(index);
    }

    pub(crate) fn step_workspace(&mut self, forward: bool) {
        self.workspaces.open_step(forward);
    }

    /// Forgets an armed kill.
    pub(crate) fn disarm(&mut self) {
        self.armed_kill = None;
        self.awaiting_button = false;
    }

    /// Window commands, then the focused workspace's top buttons.
    pub(crate) fn commands(&self) -> (&[Command], &[Command]) {
        let buttons = self.panel_workspace().map_or(&[][..], |_| &self.buttons);

        (&self.commands, buttons)
    }

    pub(crate) fn press(&mut self, key: &Key) -> Outcome {
        let name = key_name(key);
        let action = resolve(&WORKSPACE_LIST, &name);
        if action != Some(Action::Delete) {
            self.armed_kill = None;
        }
        if let Some((_, forward, _)) = HISTORY_KEYS.iter().find(|(key, _, _)| *key == name) {
            if self.screen == Screen::Armada {
                return Outcome::Idle;
            }
            if self.collapsed() {
                self.toggle_sidebar();
            } else if self.list_keyboard {
                return self.travel(*forward);
            }
            return Outcome::Idle;
        }
        action.map_or(Outcome::Idle, |action| self.run(action))
    }

    fn travel(&mut self, forward: bool) -> Outcome {
        let left = self.workspaces.focused().map(str::to_owned);
        self.workspaces.travel(forward);
        if self.workspaces.focused() == left.as_deref() {
            return Outcome::Idle;
        }
        Outcome::Opened
    }

    pub(crate) fn choose(&mut self, target: Target) -> Outcome {
        match target {
            Target::Action(action) => self.run(action),
            Target::Button(key) if key == TOGGLE_SIDEBAR_COMMAND => {
                self.toggle_sidebar();

                Outcome::Idle
            }
            Target::Button(key) if key == MORE_COMMAND => Outcome::More,
            Target::Button(key) if key == TOGGLE_BROWSER_COMMAND => Outcome::Browser,
            Target::Button(key) => Outcome::Press(key),
            Target::Tab(name) => Outcome::Tab(name),
        }
    }

    /// True when `action` must not run: a list key never acts on a selection that is not drawn. From the
    /// rail it brings the list back instead.
    fn expand_for(&mut self, action: Action) -> bool {
        let undrawn = !matches!(action, Action::New | Action::Quit);
        // Armada lists armadas in the column, so the workspace list is never drawn there
        if self.screen == Screen::Armada {
            return undrawn;
        }
        match self.column_shown() {
            Column::List => false,
            Column::Hidden => undrawn,
            Column::Rail => {
                if undrawn {
                    self.leave_list();
                }
                self.set_column(Column::List);
                undrawn
            }
        }
    }

    /// Filters the workspace list by what its search field holds.
    pub(crate) fn search(&mut self, typed: &str) {
        self.workspaces.search(typed);
    }

    fn run(&mut self, action: Action) -> Outcome {
        if action == Action::Filter {
            return self.reach_search();
        }
        self.run_on_list(action)
    }

    /// The search field takes the keyboard, so one press both expands the list and reaches it.
    fn reach_search(&mut self) -> Outcome {
        // Finished has its own field beside no sidebar
        if self.screen == Screen::Finished {
            return Outcome::Search;
        }
        self.expand_for(Action::Filter);
        match self.column_shown() {
            Column::List if self.screen != Screen::Armada => Outcome::Search,
            Column::List | Column::Rail | Column::Hidden => Outcome::Idle,
        }
    }

    fn run_on_list(&mut self, action: Action) -> Outcome {
        if self.expand_for(action) {
            return Outcome::Idle;
        }
        self.peek = Peek::after(action);
        if let Some(step) = action.step() {
            self.workspaces.select(step);
            return Outcome::Idle;
        }
        let opens_fold =
            matches!(action, Action::Enter | Action::Expand) && self.workspaces.on_fold();

        if opens_fold || action == Action::Fold {
            self.release();
            self.workspaces.toggle_fold();
        } else if action == Action::Enter {
            if self.workspaces.open_selected().is_some() {
                return Outcome::Opened;
            }
        } else if action == Action::Item {
            return self.open_item();
        } else if action == Action::New {
            return Outcome::StartItem;
        } else if action == Action::Quit {
            return Outcome::Quit;
        } else if action == Action::Freeze {
            return self.freeze();
        } else if action == Action::Delete {
            return self.kill();
        } else if action == Action::Restart {
            return self.restart();
        } else if let Some(outcome) = of_selected(action) {
            return self.on_selected(outcome);
        } else {
            self.change_view(action);
        }
        Outcome::Idle
    }

    /// Web addresses only.
    fn open_item(&self) -> Outcome {
        // the hovered card outranks the cursor's, read as it is now rather than as held
        let card = self
            .held
            .as_ref()
            .and_then(|held| {
                self.workspaces
                    .cards()
                    .iter()
                    .find(|card| card.ws == held.ws)
            })
            .or_else(|| self.workspaces.selected());
        let Some(card) = card else {
            return Outcome::Idle;
        };
        item_url(card).map_or_else(
            || Outcome::Notice(format!("no item link for {}", card.ws)),
            |url| Outcome::Link(url.to_owned()),
        )
    }

    pub(crate) fn run_on(&mut self, ws: &str, action: Action) -> Outcome {
        self.armed_kill = None;
        if !self.reveal_review(ws) {
            return Outcome::Idle;
        }
        self.run(action)
    }

    pub(crate) const fn awaiting_confirm(&self) -> bool {
        self.armed_kill.is_some()
    }

    fn on_selected(&self, outcome: fn(String) -> Outcome) -> Outcome {
        self.workspaces
            .selected()
            .map_or(Outcome::Idle, |card| outcome(card.ws.clone()))
    }

    pub(crate) fn freeze_of(&self, ws: &str) -> Outcome {
        self.workspaces
            .cards()
            .iter()
            .find(|card| card.ws == ws)
            .map_or(Outcome::Idle, freeze_card)
    }

    fn restart(&self) -> Outcome {
        self.workspaces
            .selected()
            .map_or(Outcome::Idle, restart_card)
    }

    pub(crate) fn restart_of(&mut self, ws: &str) -> Outcome {
        self.armed_kill = None;
        self.workspaces
            .cards()
            .iter()
            .find(|card| card.ws == ws)
            .map_or(Outcome::Idle, restart_card)
    }

    /// Any other action does nothing.
    fn change_view(&mut self, action: Action) {
        if action == Action::Sort {
            self.arrangement.sort = self.arrangement.sort.next(&self.decorations.sorts());
            self.held = None;
            self.arrange();
        } else if action == Action::Source {
            self.release();
            self.workspaces.toggle_focus_only();
        } else if action == Action::Group {
            self.cycle_grouping();
        } else if action == Action::View {
            self.compact = !self.compact;
        }
    }

    /// Thaws a frozen one.
    fn freeze(&self) -> Outcome {
        self.workspaces
            .selected()
            .map_or(Outcome::Idle, freeze_card)
    }

    /// The first press arms and the second, with nothing between, kills.
    fn kill(&mut self) -> Outcome {
        let Some(ws) = self.workspaces.selected().map(|card| card.ws.clone()) else {
            return Outcome::Idle;
        };
        let now = (self.clock)();
        let confirmed = self
            .armed_kill
            .take()
            .is_some_and(|(armed, at)| armed == ws && now.duration_since(at) <= KILL_ARM);
        if confirmed {
            return Outcome::Act(kill_call(&ws));
        }
        let notice = format!("kill {ws} again to confirm; unsaved work is lost");
        self.armed_kill = Some((ws, now));

        Outcome::Notice(notice)
    }
}

type OfSelected = fn(String) -> Outcome;

fn of_selected(action: Action) -> Option<OfSelected> {
    let outcomes: [(Action, OfSelected); 3] = [
        (Action::Dismiss, Outcome::Remove),
        (Action::Edit, Outcome::Editor),
        (Action::Open, Outcome::PullRequest),
    ];
    outcomes
        .into_iter()
        .find(|(bound, _)| *bound == action)
        .map(|(_, outcome)| outcome)
}

fn freeze_card(card: &Card) -> Outcome {
    let call = if card.iceboxed {
        thaw_call(&card.ws)
    } else {
        icebox_call(&card.ws)
    };

    Outcome::Act(call)
}

fn restart_card(card: &Card) -> Outcome {
    if card.iceboxed {
        return Outcome::Notice(format!("{} is {}; thaw it first", card.ws, held_word(card)));
    }
    Outcome::Act(relaunch_call(&card.ws))
}

#[cfg(test)]
mod tests {
    use crate::controller::{MORE_COMMAND, TOGGLE_SIDEBAR_COMMAND};
    use crate::layout::Column;
    use std::sync::LazyLock;
    use std::time::{Duration, Instant};

    use ob_gui_api::{
        Action, Activity, Card, Command, Key, Modifiers, Target, WORKSPACE_LIST, Workspaces,
        action_commands,
    };
    use ob_gui_views::{icebox_call, kill_call, relaunch_call, start_call, thaw_call};
    use pretty_assertions::assert_eq;

    use super::{Controller, HISTORY_KEYS, Leader, Outcome};
    use crate::more_menu::More;
    use crate::screens::Screen;
    use crate::workspace_list::ListState;

    fn key(name: &str, modifiers: Modifiers) -> Key {
        Key {
            name: name.to_owned(),
            modifiers,
        }
    }

    #[test]
    fn a_leader_key_runs_its_more_entry_without_a_top_pane() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        controller.open_workspace("b");
        let keys = [
            ("e", Modifiers::NONE, Outcome::Menu(More::Editor)),
            ("x", Modifiers::SHIFT, Outcome::Menu(More::CleanUp)),
            ("c", Modifiers::SHIFT, Outcome::Menu(More::CleanUp)),
            ("d", Modifiers::SHIFT, Outcome::Diff),
            ("t", Modifiers::NONE, Outcome::Shell),
            ("b", Modifiers::NONE, Outcome::Browser),
            ("1", Modifiers::NONE, top_key("b", "1")),
            ("p", Modifiers::NONE, top_key("b", "p")),
            ("i", Modifiers::NONE, top_key("b", "i")),
            ("w", Modifiers::NONE, top_key("b", "w")),
            (
                "enter",
                Modifiers::NONE,
                Outcome::Notice("Leader enter: no action".to_owned()),
            ),
        ];
        for (name, modifiers, expect) in keys {
            controller.leader_press(&key("space", Modifiers::CTRL));
            let outcome = controller.leader_press(&key(name, modifiers));

            assert_eq!(outcome, Some(expect), "{name}");
        }
    }

    fn top_key(ws: &str, key: &str) -> Outcome {
        Outcome::TopKey {
            ws: ws.to_owned(),
            key: key.to_owned(),
        }
    }

    fn controller() -> Controller {
        controller_of(false)
    }

    fn controller_of(review: bool) -> Controller {
        let cards = ["a", "b", "c"]
            .iter()
            .map(|ws| Card {
                ws: (*ws).to_owned(),
                activity: Activity::Idle,
                claims: Vec::new(),
                iceboxed: false,
                blocked: false,
                review,
                group: None,
                waiting_since: None,
                face: ob_gui_api::Face::default(),
                block: None,
                tasks: None,
                since: None,
                background: false,
            })
            .collect();
        let mut commands = action_commands(&WORKSPACE_LIST);
        commands.push(Command {
            title: "Top: open PR".to_owned(),
            target: Target::Button("app/open".to_owned()),
        });
        commands.push(Command {
            title: "Browser: show or hide in the diff pane".to_owned(),
            target: Target::Button(crate::controller::TOGGLE_BROWSER_COMMAND.to_owned()),
        });
        Controller::new(Workspaces::new(cards), commands)
    }

    fn press(controller: &mut Controller, name: &str, modifiers: Modifiers) -> Outcome {
        controller.press(&key(name, modifiers))
    }

    fn selected(controller: &Controller) -> Option<&str> {
        controller
            .workspaces()
            .selected()
            .map(|card| card.ws.as_str())
    }

    #[test]
    fn only_a_key_that_opens_a_workspace_says_so() {
        let mut controller = controller();
        controller.set_list_keyboard(true);
        let presses = [
            ("j", Outcome::Idle),
            ("enter", Outcome::Opened),
            ("k", Outcome::Idle),
            ("v", Outcome::Idle),
            ("enter", Outcome::Opened),
            ("enter", Outcome::Opened),
            ("h", Outcome::Opened),
            ("h", Outcome::Idle),
            ("l", Outcome::Opened),
            ("s", Outcome::Idle),
            ("f", Outcome::Idle),
        ];
        for (name, expect) in presses {
            assert_eq!(
                press(&mut controller, name, Modifiers::NONE),
                expect,
                "{name}"
            );
        }
    }

    #[test]
    fn list_keys_move_open_and_quit() {
        let mut controller = controller();
        let moves = [
            ("j", Modifiers::NONE, "b"),
            ("down", Modifiers::NONE, "c"),
            ("k", Modifiers::NONE, "b"),
            ("g", Modifiers::NONE, "a"),
            ("g", Modifiers::SHIFT, "c"),
            ("v", Modifiers::NONE, "c"),
        ];
        for (name, modifiers, expect) in moves {
            assert_eq!(press(&mut controller, name, modifiers), Outcome::Idle);
            assert_eq!(selected(&controller), Some(expect), "{name}");
        }
        press(&mut controller, "enter", Modifiers::NONE);
        assert_eq!(controller.workspaces().focused(), Some("c"));
        assert_eq!(press(&mut controller, "q", Modifiers::NONE), Outcome::Quit);
        assert_eq!(press(&mut controller, "c", Modifiers::CTRL), Outcome::Quit);
    }

    #[test]
    fn i_opens_the_hovered_cards_current_item_over_the_cursors() {
        let mut controller = controller();
        controller.hover("b", true);
        let mut cards = self::controller().workspaces().cards().to_vec();
        for card in &mut cards {
            card.face.item_url = Some(format!("https://example.test/{}", card.ws));
        }
        controller.workspaces = Workspaces::new(cards);

        assert_eq!(
            press(&mut controller, "i", Modifiers::NONE),
            Outcome::Link("https://example.test/b".to_owned())
        );
    }

    #[test]
    fn i_opens_the_item_of_the_shown_card_and_only_a_web_address() -> Result<(), String> {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        controller.apply_sidebar(&read(&[("a", "waiting-for-input")]))?;
        press(&mut controller, "g", Modifiers::NONE);
        let web = press(&mut controller, "i", Modifiers::NONE);
        let cases = [None, Some("file:///etc/passwd")];
        let refused = cases.map(|url| {
            let mut card = self::controller().workspaces().cards().first().cloned()?;
            card.face.item_url = url.map(str::to_owned);
            let mut other = Controller::new(Workspaces::new(vec![card]), Vec::new());

            Some(press(&mut other, "i", Modifiers::NONE))
        });
        let none = Some(Outcome::Notice("no item link for a".to_owned()));

        assert_eq!(
            (web, refused),
            (
                Outcome::Link("https://github.com/acme/app/issues/1".to_owned()),
                [none.clone(), none]
            )
        );
        Ok(())
    }

    #[test]
    fn a_card_action_runs_on_that_card_whatever_is_selected() {
        let cases = [
            (Action::Edit, Outcome::Editor("c".to_owned())),
            (Action::Open, Outcome::PullRequest("c".to_owned())),
            (Action::Restart, Outcome::Act(relaunch_call("c"))),
            (Action::Freeze, Outcome::Act(icebox_call("c"))),
            (Action::Dismiss, Outcome::Remove("c".to_owned())),
            (
                Action::Delete,
                Outcome::Notice("kill c again to confirm; unsaved work is lost".to_owned()),
            ),
        ];

        for (action, expect) in cases {
            let mut controller = controller();
            assert_eq!(controller.run_on("c", action), expect, "{action:?}");
            assert_eq!(
                controller.awaiting_confirm(),
                action == Action::Delete,
                "{action:?}"
            );
            assert_eq!(selected(&controller), Some("c"));
        }
        assert_eq!(controller().run_on("gone", Action::Edit), Outcome::Idle);
    }

    #[test]
    fn shift_x_asks_how_to_remove_the_selected_workspace() {
        let mut controller = controller();

        assert_eq!(
            press(&mut controller, "x", Modifiers::SHIFT),
            Outcome::Remove("a".to_owned())
        );
    }

    #[test]
    fn z_freezes_or_thaws_and_d_kills_on_a_second_press() {
        let mut controller = controller();
        let first = press(&mut controller, "d", Modifiers::NONE);
        let moved = press(&mut controller, "j", Modifiers::NONE);
        let rearmed = press(&mut controller, "d", Modifiers::NONE);
        let killed = press(&mut controller, "d", Modifiers::NONE);
        let frozen = press(&mut controller, "z", Modifiers::NONE);

        assert_eq!(
            (first, moved, rearmed, killed, frozen),
            (
                Outcome::Notice("kill a again to confirm; unsaved work is lost".to_owned()),
                Outcome::Idle,
                Outcome::Notice("kill b again to confirm; unsaved work is lost".to_owned()),
                Outcome::Act(kill_call("b")),
                Outcome::Act(icebox_call("b")),
            )
        );
    }

    #[test]
    fn n_asks_for_a_work_item_to_start() {
        let mut controller = controller();

        let asked = press(&mut controller, "n", Modifiers::NONE);

        assert_eq!(asked, Outcome::StartItem);
    }

    #[test]
    fn h_and_l_walk_back_and_forward_through_the_tabs_visited() {
        let mut controller = controller();
        for name in ["enter", "j", "enter"] {
            press(&mut controller, name, Modifiers::NONE);
        }

        controller.set_list_keyboard(false);
        press(&mut controller, "h", Modifiers::NONE);
        assert_eq!(controller.workspaces().focused(), Some("b"));
        controller.set_list_keyboard(true);

        for (name, expect) in [("h", "a"), ("l", "b")] {
            assert_eq!(
                press(&mut controller, name, Modifiers::NONE),
                Outcome::Opened
            );
            assert_eq!(controller.workspaces().focused(), Some(expect), "{name}");
            assert_eq!(selected(&controller), Some(expect), "{name}");
        }
    }

    #[test]
    fn disarming_forgets_a_leader_chord_waiting_for_its_button() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        controller.leader_press(&key("space", Modifiers::CTRL));

        controller.disarm();

        assert_eq!(controller.leader_press(&key("d", Modifiers::NONE)), None);
    }

    #[test]
    fn the_leader_chord_then_a_key_presses_that_button_of_the_open_tab() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        controller.press(&key("j", Modifiers::NONE));
        controller.press(&key("enter", Modifiers::NONE));
        let chord = |controller: &mut Controller, name: &str, modifiers| {
            controller.leader_press(&key(name, modifiers))
        };

        let steps = [
            chord(&mut controller, "r", Modifiers::NONE),
            chord(&mut controller, "space", Modifiers::CTRL),
            chord(&mut controller, "r", Modifiers::NONE),
            chord(&mut controller, "r", Modifiers::NONE),
            chord(&mut controller, "space", Modifiers::CTRL),
            chord(&mut controller, "escape", Modifiers::NONE),
        ];

        assert_eq!(
            steps,
            [
                None,
                Some(Outcome::Notice("leader: waiting for a button".to_owned())),
                Some(top_key("b", "r")),
                None,
                Some(Outcome::Notice("leader: waiting for a button".to_owned())),
                Some(Outcome::Idle),
            ]
        );
    }

    #[test]
    fn only_fleet_keeps_its_sidebar_choice_across_screens() {
        let mut controller = controller_of(true);
        let mut at = |screen, toggle: bool| {
            controller.enter_screen(screen);
            if toggle {
                controller.toggle_sidebar();
            }
            controller.column_shown()
        };
        let steps = [
            (Screen::Work, false, Column::Hidden),
            (Screen::Fleet, false, Column::List),
            (Screen::Reviews, true, Column::Rail),
            (Screen::Reviews, false, Column::Rail),
            (Screen::Perf, false, Column::Hidden),
            (Screen::Fleet, true, Column::Rail),
            (Screen::Checks, true, Column::Hidden),
            (Screen::Armada, false, Column::List),
            (Screen::Orchestrator, true, Column::Hidden),
            (Screen::Fleet, false, Column::Rail),
        ];

        for (step, (screen, toggle, expect)) in steps.into_iter().enumerate() {
            assert_eq!(at(screen, toggle), expect, "step {step}: {screen:?}");
        }
    }

    #[test]
    fn keys_that_act_on_the_cursors_workspace_are_told_from_those_that_move_it() {
        let acts = [
            Action::Freeze,
            Action::Delete,
            Action::Dismiss,
            Action::Down,
            Action::Sort,
        ]
        .map(|action| Controller::acts_on_selected(&key(action.key(), Modifiers::NONE)));

        assert_eq!(acts, [true, true, true, false, false]);
    }

    #[test]
    fn a_workspace_folded_under_other_reviews_still_takes_its_menu_actions() {
        use ob_state::REVIEWS;

        let mut controller = controller_of(true);
        controller.enter_screen(Screen::Reviews);
        controller.toggle_block(REVIEWS);

        assert_eq!(
            controller.run_on("b", Action::Freeze),
            Outcome::Act(icebox_call("b"))
        );
    }

    #[test]
    fn no_workspace_list_key_acts_behind_the_armada_list() {
        let mut controller = controller_of(true);
        controller.enter_screen(Screen::Armada);

        let outcomes = [Action::Delete, Action::Freeze, Action::Filter]
            .map(|action| controller.press(&key(action.key(), Modifiers::NONE)));

        assert_eq!(outcomes, [Outcome::Idle, Outcome::Idle, Outcome::Idle]);
        controller.toggle_sidebar();
        for action in [Action::Freeze, Action::Filter] {
            controller.press(&key(action.key(), Modifiers::NONE));
        }
        assert_eq!(controller.column_shown(), Column::Rail);
    }

    #[test]
    fn a_pr_key_on_a_collapsed_review_list_only_brings_it_back() {
        let mut controller = controller();
        controller.enter_screen(Screen::Reviews);
        controller.toggle_sidebar();

        let first = controller.expand_reviews();
        let second = controller.expand_reviews();

        assert_eq!(
            (first, second, controller.column_shown()),
            (true, false, Column::List)
        );
    }

    #[test]
    fn reviews_keeps_its_column_with_nothing_to_review_until_it_is_collapsed() {
        let mut none = controller();
        none.enter_screen(Screen::Reviews);
        let entered = none.column_shown();
        none.toggle_sidebar();
        let toggled = none.column_shown();
        none.enter_screen(Screen::Work);
        none.enter_screen(Screen::Reviews);

        assert_eq!(
            (entered, toggled, none.column_shown()),
            (Column::List, Column::Rail, Column::List)
        );
    }

    #[test]
    fn only_fleet_and_reviews_draw_a_workspaces_panels() {
        let cases = [
            (Screen::Fleet, Some("a")),
            (Screen::Reviews, None),
            (Screen::Orchestrator, None),
            (Screen::Work, None),
            (Screen::Prs, None),
            (Screen::Running, None),
            (Screen::Checks, None),
            (Screen::Finished, None),
            (Screen::Audit, None),
            (Screen::Armada, None),
            (Screen::Repos, None),
            (Screen::Perf, None),
        ];

        for (screen, expect) in cases {
            let mut controller = controller();
            controller.open_workspace("a");
            controller.enter_screen(screen);

            assert_eq!(controller.panel_workspace(), expect, "{screen:?}");
        }
    }

    #[test]
    fn a_hidden_panel_takes_no_leader_key() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        controller.open_workspace("a");
        controller.enter_screen(Screen::Work);

        controller.leader_press(&key("space", Modifiers::CTRL));
        let outcome = controller.leader_press(&key("p", Modifiers::NONE));

        assert_eq!(
            outcome,
            Some(Outcome::Notice("Leader p: no workspace is open".to_owned()))
        );
    }

    #[test]
    fn top_buttons_are_offered_only_beside_their_panel() {
        let mut controller = controller();
        controller.open_workspace("a");
        controller.apply_top(TOP).expect("reads");

        let offered = [Screen::Work, Screen::Fleet].map(|screen| {
            controller.enter_screen(screen);
            !controller.commands().1.is_empty()
        });

        assert_eq!(offered, [false, true]);
    }

    #[test]
    fn a_list_key_on_another_screen_expands_before_acting() {
        let mut controller = controller_of(true);
        controller.enter_screen(Screen::Reviews);
        controller.toggle_sidebar();

        press(&mut controller, "j", Modifiers::NONE);
        let first = (
            controller.collapsed(),
            selected(&controller).map(str::to_owned),
        );
        press(&mut controller, "j", Modifiers::NONE);

        assert_eq!(
            (first, selected(&controller)),
            ((false, Some("a".to_owned())), Some("b"))
        );
    }

    #[test]
    fn a_list_key_does_nothing_while_the_sidebar_is_hidden() {
        let cases = [
            "j",
            "x",
            "enter",
            Action::Freeze.key(),
            Action::Filter.key(),
            HISTORY_KEYS[0].0,
        ];

        for name in cases {
            // The Orchestrator lists every workspace, so a key would have a card to act on.
            let mut controller = controller_of(false);
            controller.enter_screen(Screen::Orchestrator);
            let before = selected(&controller).map(str::to_owned);

            let outcomes = [(); 2].map(|()| press(&mut controller, name, Modifiers::NONE));

            assert_eq!(
                (outcomes, controller.column_shown(), selected(&controller)),
                (
                    [Outcome::Idle, Outcome::Idle],
                    Column::Hidden,
                    before.as_deref()
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn the_leader_then_s_toggles_the_sidebar_and_a_list_key_expands_it() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        let toggle = |controller: &mut Controller| {
            controller.leader_press(&key("space", Modifiers::CTRL));
            controller.leader_press(&key("s", Modifiers::NONE))
        };

        assert_eq!(toggle(&mut controller), Some(Outcome::Idle));
        assert_eq!(controller.collapsed(), true);
        toggle(&mut controller);
        assert_eq!(controller.collapsed(), false);

        toggle(&mut controller);
        press(&mut controller, "h", Modifiers::NONE);
        assert_eq!(controller.collapsed(), false);

        controller.leader_press(&key("space", Modifiers::CTRL));
        controller.toggle_sidebar();
        assert_eq!(controller.awaiting_button(), false);
        controller.toggle_sidebar();

        toggle(&mut controller);
        let first = press(&mut controller, "z", Modifiers::NONE);
        assert_eq!(first, Outcome::Idle);
        assert_eq!(controller.collapsed(), false);

        toggle(&mut controller);
        controller.choose(Target::Button(TOGGLE_SIDEBAR_COMMAND.to_owned()));
        assert_eq!(controller.collapsed(), false);
    }

    #[test]
    fn the_leader_then_a_dot_and_the_palette_open_the_more_menu() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        controller.leader_press(&key("space", Modifiers::CTRL));

        let chord = controller.leader_press(&key(".", Modifiers::NONE));
        let palette = controller.choose(Target::Button(MORE_COMMAND.to_owned()));

        assert_eq!((chord, palette), (Some(Outcome::More), Outcome::More));
    }

    #[test]
    fn a_restart_by_name_leaves_a_collapsed_sidebar_alone() {
        let mut controller = controller();
        controller.toggle_sidebar();

        let outcome = controller.restart_of("c");

        assert_eq!(
            (outcome, controller.collapsed()),
            (Outcome::Act(relaunch_call("c")), true)
        );
    }

    #[test]
    fn a_leader_is_a_modifier_and_a_key() {
        let cases = [
            ("ctrl-space", true),
            ("alt-x", true),
            ("off", false),
            ("", false),
            ("shift-x", false),
            ("ctrl-", false),
        ];
        for (text, valid) in cases {
            assert_eq!(Leader::parse(text).is_some(), valid, "{text}");
        }
    }

    fn read(groups: &[(&str, &str)]) -> String {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-sidebar.full.json"
        ))
        .unwrap_or_default();
        let mut body = fixture.clone();
        let rows: Vec<serde_json::Value> = groups
            .iter()
            .filter_map(|(ws, group)| {
                let mut row = fixture.get("workspaces")?.get(0)?.clone();
                let fields = row.as_object_mut()?;

                fields.insert("ws".to_owned(), (*ws).into());
                fields.insert("group".to_owned(), (*group).into());
                fields.remove("waitingSince");
                Some(row)
            })
            .collect();

        if let Some(fields) = body.as_object_mut() {
            fields.insert("workspaces".to_owned(), rows.into());
        }
        body.to_string()
    }

    fn placed(controller: &Controller) -> Vec<(&str, &str)> {
        controller
            .workspaces()
            .cards()
            .iter()
            .filter_map(|card| Some((card.ws.as_str(), card.group.as_deref()?)))
            .collect()
    }

    #[test]
    fn a_bad_read_leaves_the_next_unchanged_one_unchanged() {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let waiting = read(&[("a", "waiting-for-input")]);

        assert_eq!(controller.apply_sidebar(&waiting), Ok(true));
        assert_eq!(controller.apply_sidebar("not json").is_err(), true);
        assert_eq!(controller.apply_sidebar(&waiting), Ok(false));
    }

    #[test]
    fn a_card_under_the_pointer_changes_group_only_after_it_leaves() -> Result<(), String> {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let before = [("a", "burning-tokens"), ("b", "burning-tokens")];
        let after = [("a", "burning-tokens"), ("b", "waiting-for-input")];
        controller.apply_sidebar(&read(&before))?;

        assert_eq!(controller.hover("b", true), true);
        controller.apply_sidebar(&read(&after))?;
        assert_eq!(placed(&controller), before);

        assert_eq!(controller.hover("b", false), true);
        assert_eq!(placed(&controller), [after[1], after[0]]);
        Ok(())
    }

    #[test]
    fn the_hover_card_follows_the_cursor_only_after_a_move_and_with_the_keyboard() {
        let mut controller = controller();
        let at_start = controller.peek(true).map(str::to_owned);
        press(&mut controller, "j", Modifiers::NONE);
        let moved = (
            controller.peek(true).map(str::to_owned),
            controller.peek(false).map(str::to_owned),
        );
        controller.stop_peeking();

        assert_eq!(
            (at_start, moved, controller.peek(true)),
            (None, (Some("b".to_owned()), None), None)
        );
    }

    #[test]
    fn a_sidebar_read_says_whether_the_cards_changed() {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let one = read(&[("a", "burning-tokens")]);

        assert_eq!(controller.apply_sidebar(&one), Ok(true));
        assert_eq!(controller.apply_sidebar(&one), Ok(false));
        assert_eq!(controller.apply_sidebar(&read(&[])), Ok(true));
    }

    #[test]
    fn the_view_keys_cycle_the_sort_hide_the_working_cards_and_toggle_compact_cards()
    -> Result<(), String> {
        let row = |ws: &str, group: &str, since: u64| {
            serde_json::json!({
                "ws": ws, "agent": {"state": "idle"}, "repos": [], "iceboxed": false,
                "blocked": false, "group": group, "waitingSince": since,
            })
        };
        let body = serde_json::json!({"workspaces": [
            row("b", "waiting-for-input", 1),
            row("a", "waiting-for-input", 2),
            row("w", "burning-tokens", 3),
        ]});
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        controller.apply_sidebar(&body.to_string())?;
        let order = |controller: &Controller| -> Vec<String> {
            controller
                .workspaces()
                .cards()
                .iter()
                .map(|card| card.ws.clone())
                .collect()
        };
        let press = |controller: &mut Controller, name: &str| {
            controller.press(&Key {
                name: name.to_owned(),
                modifiers: Modifiers::NONE,
            })
        };

        assert_eq!(order(&controller), ["b", "a", "w"]);
        press(&mut controller, "s");
        assert_eq!(order(&controller), ["a", "b", "w"]);

        press(&mut controller, "f");
        assert_eq!(controller.workspaces().hidden(), Some(1));
        press(&mut controller, "f");
        assert_eq!(controller.workspaces().hidden(), None);

        press(&mut controller, "v");
        assert!(controller.compact());
        press(&mut controller, "v");
        assert!(!controller.compact());
        Ok(())
    }

    #[test]
    fn the_group_key_walks_the_decorator_groups_and_returns_to_the_state_blocks()
    -> Result<(), String> {
        let body = |group: serde_json::Value| {
            serde_json::json!({
                "decorators": [{"id": "area"}],
                "workspaces": [{"ws": "a", "agent": {"state": "idle"}, "repos": [], "iceboxed": false,
                    "blocked": false, "group": "idle", "decor": {"group": group}}],
            })
            .to_string()
        };
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        controller.apply_sidebar(&body(serde_json::json!({"area": "web"})))?;
        let block = |controller: &Controller| {
            controller
                .workspaces()
                .cards()
                .first()
                .and_then(|card| card.block.clone())
        };
        let group = Key {
            name: "b".to_owned(),
            modifiers: Modifiers::NONE,
        };

        controller.press(&group);
        assert_eq!(block(&controller).as_deref(), Some("web"));
        controller.press(&group);
        assert_eq!(block(&controller).as_deref(), Some("Idle"));

        controller.press(&group);
        controller.hover("a", true);
        controller.apply_sidebar(&body(serde_json::json!({"area": "docs"})))?;
        assert_eq!(block(&controller).as_deref(), Some("web"));
        controller.hover("a", false);
        assert_eq!(block(&controller).as_deref(), Some("docs"));

        controller.hover("a", true);
        controller.apply_sidebar(&body(serde_json::json!({})))?;
        assert_eq!(controller.arrangement().grouping, None);
        assert_eq!(block(&controller).as_deref(), Some("Idle"));
        Ok(())
    }

    #[test]
    fn enter_on_a_folded_head_opens_it_without_opening_a_tab() -> Result<(), String> {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        controller.apply_sidebar(&read(&[("a", "burning-tokens")]))?;

        assert_eq!(controller.workspaces().selected().is_none(), true);
        press(&mut controller, "enter", Modifiers::NONE);

        assert_eq!(
            controller
                .workspaces()
                .selected()
                .map(|card| card.ws.as_str()),
            Some("a")
        );
        assert_eq!(controller.workspaces().tabs(), Vec::<String>::new());
        Ok(())
    }

    #[test]
    fn z_on_a_frozen_workspace_thaws_it() {
        let mut controller = Controller::new(
            Workspaces::new(vec![Card {
                review: false,
                ws: "a".to_owned(),
                activity: Activity::Idle,
                claims: Vec::new(),
                iceboxed: true,
                blocked: false,
                group: None,
                waiting_since: None,
                face: ob_gui_api::Face::default(),
                block: None,
                tasks: None,
                since: None,
                background: false,
            }]),
            Vec::new(),
        );

        assert_eq!(
            press(&mut controller, "z", Modifiers::NONE),
            Outcome::Act(thaw_call("a"))
        );
    }

    #[test]
    fn the_browser_is_toggled_from_the_palette_and_after_the_leader() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        let palette = controller.choose(Target::Button(
            crate::controller::TOGGLE_BROWSER_COMMAND.to_owned(),
        ));
        controller.leader_press(&key("space", Modifiers::CTRL));
        let leader = controller.leader_press(&key("b", Modifiers::NONE));

        assert_eq!(
            (palette, leader),
            (Outcome::Browser, Some(Outcome::Browser))
        );
    }

    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    const TOP: &str = include_str!("../../../proto/fixtures/gui/gui-top.full.json");

    #[test]
    fn a_number_starts_a_ready_work_item_only_while_there_is_no_workspace() {
        const WORKLIST: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.full.json");
        let number = |name| key(name, Modifiers::NONE);
        let mut empty = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let mut busy = controller();

        assert!(empty.apply_worklist(WORKLIST));
        assert!(busy.apply_worklist(WORKLIST));

        assert_eq!(
            empty.start_suggested(&number("1"), &ListState::Ready),
            Some(Outcome::Act(start_call("app", "1")))
        );
        assert_eq!(
            empty.start_suggested(&number("2"), &ListState::Ready),
            None,
            "not ready"
        );
        assert_eq!(empty.start_suggested(&number("0"), &ListState::Ready), None);
        assert_eq!(busy.start_suggested(&number("1"), &ListState::Ready), None);
        for hidden in [ListState::Loading, ListState::Failed("down".to_owned())] {
            assert_eq!(empty.start_suggested(&number("1"), &hidden), None);
        }
    }

    #[test]
    fn a_take_over_moving_on_redraws_though_no_card_changed() {
        let mut controller = controller();
        let at = |done: u64| {
            let mut sidebar: serde_json::Value = serde_json::from_str(SIDEBAR).unwrap();
            sidebar["restore"] =
                serde_json::json!({ "done": done, "total": 2, "current": null, "pending": [] });
            sidebar.to_string()
        };

        let changed: Vec<_> = [at(0), at(0), at(1), SIDEBAR.to_owned()]
            .iter()
            .map(|body| controller.apply_sidebar(body).unwrap())
            .collect();

        assert_eq!(changed, [true, false, true, true]);
        assert_eq!(controller.restore(), None);
    }

    #[test]
    fn a_sidebar_read_replaces_the_list_and_closes_tabs_of_gone_workspaces() {
        let mut controller = controller();
        press(&mut controller, "enter", Modifiers::NONE);
        assert_eq!(controller.workspaces().tabs(), ["a".to_owned()]);

        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok(true));

        let names: Vec<_> = controller
            .workspaces()
            .cards()
            .iter()
            .map(|card| card.ws.as_str())
            .collect();
        assert_eq!(names, ["ws1", "ws2"]);
        assert_eq!(controller.workspaces().tabs(), Vec::<String>::new());
    }

    #[test]
    fn a_sidebar_read_keeps_the_server_version_and_usage_limits() {
        let mut controller = controller();

        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok(true));

        let server = controller.workspaces().server();
        assert_eq!(server.version.as_deref(), Some("1.2.3"));
        assert_eq!(server.five_hour.map(|window| window.pct), Some(43));
        assert_eq!(
            server.weekly.map(|window| window.resets_at),
            Some(4_000_300_000_000)
        );
    }

    #[test]
    fn a_read_that_moves_only_the_usage_limits_still_redraws() {
        let mut controller = controller();
        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok(true));
        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok(false));

        let spent_more = SIDEBAR.replace("4000300000000", "4000300000001");

        assert_eq!(controller.apply_sidebar(&spent_more), Ok(true));
    }

    #[test]
    fn a_bad_sidebar_or_top_body_changes_nothing() {
        let mut controller = controller();

        assert_eq!(controller.apply_sidebar("not json").is_err(), true);
        assert_eq!(controller.apply_top("{}").is_err(), true);
        assert_eq!(controller.workspaces().cards().len(), 3);
    }

    #[test]
    fn a_top_read_adds_its_buttons_to_the_palette() {
        let mut controller = controller();
        controller.open_workspace("a");

        assert_eq!(controller.apply_top(TOP), Ok(()));

        let buttons: Vec<&Target> = controller
            .commands()
            .1
            .iter()
            .map(|command| &command.target)
            .collect();
        assert_eq!(buttons, [&Target::Button("app/open".to_owned())]);
    }

    #[test]
    fn dd_kills_when_keys_arrive_as_the_window_sends_them() {
        let armed = Outcome::Notice("kill a again to confirm; unsaved work is lost".to_owned());
        let cases = [
            (vec!["d", "d"], Outcome::Act(kill_call("a"))),
            (vec!["d", "r", "d"], armed.clone()),
            (vec!["d"], armed),
        ];

        for (keys, expected) in cases {
            let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
            let mut last = Outcome::Idle;
            for name in &keys {
                // the window's capture handler asks for a leader chord first
                last = controller
                    .leader_press(&key(name, Modifiers::NONE))
                    .unwrap_or_else(|| press(&mut controller, name, Modifiers::NONE));
            }

            assert_eq!(last, expected, "{keys:?}");
        }
    }

    fn start_of_time() -> Instant {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);

        *START
    }

    #[test]
    fn a_second_d_kills_only_within_five_seconds_of_the_first() {
        let armed = Outcome::Notice("kill a again to confirm; unsaved work is lost".to_owned());
        let cases: [(fn() -> Instant, Outcome); 2] = [
            (
                || start_of_time() + Duration::from_secs(5),
                Outcome::Act(kill_call("a")),
            ),
            (|| start_of_time() + Duration::from_secs(6), armed),
        ];

        for (later, expected) in cases {
            let mut controller = controller();
            controller.clock = start_of_time;
            press(&mut controller, "d", Modifiers::NONE);
            controller.clock = later;

            assert_eq!(press(&mut controller, "d", Modifiers::NONE), expected);
        }
    }

    #[test]
    fn search_opens_on_ctrl_k_and_on_cmd_k_only_on_macos() {
        let opened = ["ctrl-k", "super-k", "k"].map(|key| {
            [false, true].map(|macos| super::opens_palette(key, macos, super::Chord::Free))
        });
        let bound =
            ["ctrl-k", "super-k"].map(|key| super::opens_palette(key, true, super::Chord::Bound));

        assert_eq!(opened, [[true, true], [false, true], [false, false]]);
        assert_eq!(bound, [true, false]);
    }

    #[test]
    fn a_palette_key_disarms_the_kill_and_extra_modifiers_miss_the_leader() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        press(&mut controller, "d", Modifiers::NONE);
        controller.disarm();
        let again = press(&mut controller, "d", Modifiers::NONE);
        let wider = controller.leader_press(&key("space", Modifiers::CTRL.with(Modifiers::SHIFT)));

        assert_eq!(
            (again, wider),
            (
                Outcome::Notice("kill a again to confirm; unsaved work is lost".to_owned()),
                None
            )
        );
    }
}
