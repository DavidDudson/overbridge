//! What a key press does to the window's state: pure, so the bindings are tested without a window.

use std::time::{Duration, Instant};

use ob_browser::{DiffSlot, SlotAction, TOGGLE_COMMAND};
use ob_gui_api::{
    Action, Card, Command, Key, Modifiers, Target, WORKSPACE_LIST, Workspaces, key_name, resolve,
};
use ob_gui_views::{
    ActionCall, Query, Ready, button_press_call, icebox_call, kill_call, relaunch_call, rows,
    start_call, thaw_call,
};
use ob_proto::gui::{Restore, RowDecor, Sidebar, Top, WorkRow, Worklist};

use crate::changes::{Change, States};
use crate::sidebar::{self, Arrangement, Decorations, ListSort};
use crate::workspace_list::{self, ListState, Shown};

/// What the window must do after a key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Redraw or nothing: the state already changed.
    Idle,
    Opened,
    Quit,
    Remove(String),
    /// A top-panel button was chosen; its `<repo>/<id>` key.
    Press(String),
    /// An orchestration tab was chosen, by its name.
    Tab(String),
    /// The browser took the diff pane's slot or gave it back; the shell carries it out.
    Slot(SlotAction),
    /// An action for obd to carry out; the shell posts it.
    Act(ActionCall),
    /// A line to show the user, such as a prompt for the next key.
    Notice(String),
    /// A web address the shell opens in the browser.
    Link(String),
    /// Open an editor on this workspace's folder.
    Editor(String),
    /// Open the pull request of this workspace in the browser.
    PullRequest(String),
    More,
}

pub(crate) const OPEN_PALETTE: &str = "ctrl-k";

/// The list's keys that walk the tabs visited, whether each goes forward, and what the shortcuts sheet says it does.
pub(crate) const HISTORY_KEYS: [(&str, bool, &str); 2] = [
    ("h", false, "Back through the tabs visited"),
    ("l", true, "Forward through the tabs visited"),
];

/// The chord that arms a top panel button press: `[keys] leader`, as `OB_GUI_LEADER` names it (`ctrl-space`, `alt-x`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Leader {
    modifier: Modifiers,
    key: String,
}

impl Leader {
    /// The chord as the keymap writes it, such as `ctrl-space`.
    pub(crate) fn name(&self) -> String {
        let modifier = if self.modifier == Modifiers::CTRL {
            "ctrl"
        } else {
            "alt"
        };

        format!("{modifier}-{}", self.key)
    }

    /// The chord `text` names; none for `off`, an empty value or anything else that is not a modifier and a key.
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

/// What the sidebar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    List,
    Rail,
}

/// The palette's command that collapses or expands the sidebar.
pub(crate) const TOGGLE_SIDEBAR_COMMAND: &str = "window:sidebar";

/// The key after the leader that collapses or expands the sidebar, ahead of the top panel buttons.
pub(crate) const TOGGLE_SIDEBAR_KEY: &str = "s";

pub(crate) const MORE_COMMAND: &str = "window:more";

pub(crate) const MORE_KEY: &str = ".";

/// Whether the last key moved the cursor, so the card under it shows its hover card.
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

/// How many work items the empty screen offers, each on its number key.
const SUGGESTED: usize = 3;

/// A second `d` this long after the first still kills, as in the tmux sidebar.
const KILL_ARM: Duration = Duration::from_secs(5);

pub(crate) struct Controller {
    workspaces: Workspaces,
    /// The cards as the server last told them.
    latest: Vec<Card>,
    /// What each workspace was last seen in, so a notice tells only a change.
    states: States,
    /// The card under the pointer as it was when the pointer came, so it keeps its place until the pointer leaves.
    held: Option<Card>,
    peek: Peek,
    /// What the decorators said of the held card when it was held.
    held_decor: Option<RowDecor>,
    arrangement: Arrangement,
    decorations: Decorations,
    compact: bool,
    commands: Vec<Command>,
    /// The focused workspace's top-panel buttons, as the server last told them.
    buttons: Vec<Command>,
    slot: DiffSlot,
    /// The workspace whose kill the last key armed, and when; any other key disarms it.
    armed_kill: Option<(String, Instant)>,
    /// Times the kill's second press.
    clock: fn() -> Instant,
    /// The text of the open new-workspace prompt, `<repo> <id>`; none when it is closed.
    prompt: Option<String>,
    leader: Option<Leader>,
    /// Whether the leader chord was pressed and the next key picks a button.
    awaiting_button: bool,
    column: Column,
    /// The agents the server is still attaching to; none once it has them all.
    restore: Option<Restore>,
    /// The top items of the work list that are ready to start.
    suggested: Vec<WorkRow>,
    /// Whether the workspace list has the keyboard: a key a pane leaves reaches `press` too.
    list_keyboard: bool,
}

impl Controller {
    /// `window_available` is whether a compositor adapter can place the browser's window over the slot.
    pub(crate) fn new(
        workspaces: Workspaces,
        commands: Vec<Command>,
        window_available: bool,
    ) -> Self {
        Self {
            workspaces: workspaces.with_open(sidebar::first_open()),
            latest: Vec::new(),
            states: States::default(),
            held: None,
            peek: Peek::Off,
            held_decor: None,
            arrangement: Arrangement::default(),
            decorations: Decorations::default(),
            compact: false,
            commands,
            buttons: Vec::new(),
            slot: DiffSlot::new(window_available),
            armed_kill: None,
            clock: Instant::now,
            prompt: None,
            leader: None,
            awaiting_button: false,
            column: Column::List,
            restore: None,
            suggested: Vec::new(),
            list_keyboard: true,
        }
    }

    /// Sets the leader chord; none leaves the buttons to the palette.
    pub(crate) fn with_leader(mut self, leader: Option<Leader>) -> Self {
        self.leader = leader;
        self
    }

    pub(crate) fn leader_name(&self) -> Option<String> {
        self.leader.as_ref().map(Leader::name)
    }

    pub(crate) const fn collapsed(&self) -> bool {
        matches!(self.column, Column::Rail)
    }

    /// Whether the leader chord was pressed and its button key is still to come.
    pub(crate) const fn awaiting_button(&self) -> bool {
        self.awaiting_button
    }

    /// Collapses the sidebar to its rail, or expands it.
    pub(crate) fn toggle_sidebar(&mut self) {
        self.release();
        // a click can toggle between the leader chord and its button key
        self.awaiting_button = false;
        // the rail has no place for the prompt, which would go on taking every key
        self.prompt = None;
        self.peek = Peek::Off;
        self.column = match self.column {
            Column::List => Column::Rail,
            Column::Rail => Column::List,
        };
    }

    /// The leader chord and the button key after it, which must reach the controller before a terminal pane sees the keys.
    /// None when `key` is not part of a chord and goes on to the pane that has focus.
    pub(crate) fn leader_press(&mut self, key: &Key) -> Option<Outcome> {
        // every key passes here before `press`, so the kill key must stay armed
        if self.awaiting_button || resolve(&WORKSPACE_LIST, &key_name(key)) != Some(Action::Delete)
        {
            self.armed_kill = None;
        }
        if self.awaiting_button {
            self.awaiting_button = false;
            let name = key_name(key);
            if name == TOGGLE_SIDEBAR_KEY {
                self.toggle_sidebar();

                return Some(Outcome::Idle);
            }
            if name == MORE_KEY {
                return Some(Outcome::More);
            }
            let ws = self.workspaces.focused().map(str::to_owned);

            return Some(match ws {
                Some(ws) if name.chars().count() == 1 => {
                    Outcome::Act(button_press_call(&ws, &name))
                }
                Some(_) | None => Outcome::Idle,
            });
        }
        if self
            .leader
            .as_ref()
            .is_some_and(|leader| leader.matches(key))
        {
            self.awaiting_button = true;

            return Some(Outcome::Notice("leader: press a button key".to_owned()));
        }

        None
    }

    /// Says whether the workspace list has the keyboard; the history keys do nothing while it does not.
    pub(crate) const fn set_list_keyboard(&mut self, has: bool) {
        self.list_keyboard = has;
    }

    pub(crate) const fn workspaces(&self) -> &Workspaces {
        &self.workspaces
    }

    pub(crate) const fn arrangement(&self) -> &Arrangement {
        &self.arrangement
    }

    /// Whether the cards draw on one row each.
    pub(crate) const fn compact(&self) -> bool {
        self.compact
    }

    fn arrange(&mut self) {
        let cards = self.arranged();

        self.workspaces.replace(cards);
    }

    fn arranged(&self) -> Vec<Card> {
        let held = self.held.as_ref();
        let decor = held.map(|card| self.decorations.holding(&card.ws, self.held_decor.clone()));

        sidebar::arranged(
            self.latest.clone(),
            held,
            &self.arrangement,
            decor.as_ref().unwrap_or(&self.decorations),
        )
    }

    /// Returns to the default sort or the state blocks when the decorator behind the one shown gives nothing any more.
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
        let cards = self.arranged();
        self.workspaces.regroup(cards, grouped);
    }

    /// The group view after the one shown: each decorator that gave a group, then the state blocks again.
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
    fn release(&mut self) {
        if self.held.take().is_some() {
            self.arrange();
        }
    }

    /// The pointer came onto the card of `ws` (`over`) or left it. Returns whether the window has to be drawn again.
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
        } else {
            self.held = None;
        }
        self.arrange();

        true
    }

    /// The list lost the keyboard: its cursor shows no hover card until it moves again.
    pub(crate) const fn stop_peeking(&mut self) {
        self.peek = Peek::Off;
    }

    /// The workspace whose hover card shows: the one under the pointer, else the one the cursor was just moved to while
    /// the list has the `keyboard`.
    pub(crate) fn peek(&self, keyboard: bool) -> Option<&str> {
        self.held
            .as_ref()
            .or_else(|| {
                self.workspaces
                    .selected()
                    .filter(|_| keyboard && self.peek == Peek::OnCursor)
            })
            .map(|card| card.ws.as_str())
    }

    /// Opens or folds `block`, as a click on its head does.
    pub(crate) fn toggle_block(&mut self, block: &str) {
        self.release();
        self.workspaces.toggle_block(block);
    }

    /// Takes in a `GET /view/sidebar` body: the list is replaced and tabs of workspaces that are gone close. A body that is not
    /// a sidebar leaves the list as it was and says why. Returns whether any card or server fact changed, and what changed since the last
    /// body as notices.
    pub(crate) fn apply_sidebar(&mut self, body: &str) -> Result<(bool, Vec<Change>), String> {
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
        self.latest = cards;
        self.decorations = decorations;
        self.drop_unoffered();
        let latest = &self.latest;
        self.held
            .take_if(|held| !latest.iter().any(|card| card.ws == held.ws));
        self.arrange();

        Ok((changed, self.states.take_in(&sidebar)))
    }

    pub(crate) const fn restore(&self) -> Option<&Restore> {
        self.restore.as_ref()
    }

    pub(crate) fn suggested(&self) -> &[WorkRow] {
        &self.suggested
    }

    /// Takes in a `GET /view/worklist` body. Returns whether the suggested items changed; a body that is not a work list
    /// leaves them as they were.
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

    /// The start a number key asks for while the suggestions are on screen; none for any other key or state.
    pub(crate) fn start_suggested(&self, key: &Key, list: &ListState) -> Option<Outcome> {
        let empty = self.workspaces.cards().is_empty();
        if workspace_list::shown(list, empty, self.restore()) != Some(Shown::NoWorkspaces)
            || self.prompt.is_some()
        {
            return None;
        }
        let number: usize = key_name(key).parse().ok()?;
        let item = self.suggested.get(number.checked_sub(1)?)?;

        Some(Outcome::Act(start_call(&item.repo, &item.id)))
    }

    /// Drops what was seen, for a switch to another server: its first read posts nothing.
    pub(crate) fn forget_states(&mut self) {
        self.states = States::default();
    }

    /// Open and focus the workspace `ws`; false when it is gone.
    pub(crate) fn open_workspace(&mut self, ws: &str) -> bool {
        self.workspaces.open(ws).is_some()
    }

    /// Takes in a `GET /view/top/<ws>` body: its buttons become palette commands. A body that is not a top view leaves them as they were.
    pub(crate) fn apply_top(&mut self, body: &str) -> Result<(), String> {
        let top: Top = serde_json::from_str(body).map_err(|error| error.to_string())?;
        self.buttons = sidebar::buttons(&top);

        Ok(())
    }

    /// Focus the next or the previous opened tab.
    pub(crate) fn cycle_tab(&mut self, forward: bool) {
        self.workspaces.cycle_tab(forward);
    }

    /// Close the focused tab.
    pub(crate) fn close_tab(&mut self) {
        self.workspaces.close_focused();
    }

    /// Open the next workspace that waits on the user.
    pub(crate) fn open_next_waiting(&mut self) {
        self.workspaces.open_next_waiting();
    }

    /// Open the workspace numbered `index` (0-based).
    pub(crate) fn goto_workspace(&mut self, index: usize) {
        self.workspaces.open_at(index);
    }

    /// Open the next or the previous workspace.
    pub(crate) fn step_workspace(&mut self, forward: bool) {
        self.workspaces.open_step(forward);
    }

    /// Forgets a first kill key, as opening the palette does.
    pub(crate) fn disarm(&mut self) {
        self.armed_kill = None;
        self.awaiting_button = false;
    }

    /// The window's own commands, then the focused workspace's top buttons.
    pub(crate) fn commands(&self) -> (&[Command], &[Command]) {
        (&self.commands, &self.buttons)
    }

    /// The text typed into the new-workspace prompt, when it is open.
    pub(crate) fn prompt(&self) -> Option<&str> {
        self.prompt.as_deref()
    }

    /// Apply one key press; `text` is what the press types, when it types anything.
    pub(crate) fn press(&mut self, key: &Key, text: Option<&str>) -> Outcome {
        let name = key_name(key);
        if self.prompt.is_some() {
            self.armed_kill = None;
            return self.press_in_prompt(&name, text);
        }
        let action = resolve(&WORKSPACE_LIST, &name);
        if action != Some(Action::Delete) {
            self.armed_kill = None;
        }
        if let Some((_, forward, _)) = HISTORY_KEYS.iter().find(|(key, _, _)| *key == name) {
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

    fn press_in_prompt(&mut self, name: &str, text: Option<&str>) -> Outcome {
        let Some(line) = self.prompt.as_mut() else {
            return Outcome::Idle;
        };
        match name {
            "escape" => self.prompt = None,
            "enter" => {
                let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
                if let [repo, id] = words.as_slice() {
                    let call = start_call(repo, id);
                    self.prompt = None;
                    return Outcome::Act(call);
                }
                return Outcome::Notice("new workspace takes <repo> <id>".to_owned());
            }
            "backspace" => {
                line.pop();
            }
            _ => {
                if let Some(typed) =
                    text.filter(|typed| typed.chars().all(|letter| !letter.is_control()))
                {
                    line.push_str(typed);
                }
            }
        }
        Outcome::Idle
    }

    /// Carries out a command picked from the palette.
    pub(crate) fn choose(&mut self, target: Target) -> Outcome {
        match target {
            Target::Action(action) => self.run(action),
            Target::Button(key) if key == TOGGLE_SIDEBAR_COMMAND => {
                self.toggle_sidebar();

                Outcome::Idle
            }
            Target::Button(key) if key == MORE_COMMAND => Outcome::More,
            Target::Button(key) if key == TOGGLE_COMMAND => Outcome::Slot(self.slot.toggle()),
            Target::Button(key) => Outcome::Press(key),
            Target::Tab(name) => Outcome::Tab(name),
        }
    }

    /// Whether `action` only brought the list back: a list key must never act on a selection the rail does not show.
    fn expand_for(&mut self, action: Action) -> bool {
        let hidden = self.collapsed() && !matches!(action, Action::New | Action::Quit);
        if hidden {
            self.toggle_sidebar();
        } else {
            self.column = Column::List;
        }
        hidden
    }

    fn run(&mut self, action: Action) -> Outcome {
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
            self.prompt = Some(String::new());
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

    /// Opens the item of the card whose hover card shows, else of the selected one; web addresses only.
    fn open_item(&self) -> Outcome {
        let card = self
            .peek(true)
            .and_then(|ws| self.workspaces.cards().iter().find(|card| card.ws == ws))
            .or_else(|| self.workspaces.selected());
        let Some(card) = card else {
            return Outcome::Idle;
        };
        let url = card.face.item_url.as_deref();

        url.filter(|url| url.starts_with("https://") || url.starts_with("http://"))
            .map_or_else(
                || Outcome::Notice(format!("no item link for {}", card.ws)),
                |url| Outcome::Link(url.to_owned()),
            )
    }

    /// Runs `action` on the card of `ws`, as its key does on the selected card.
    pub(crate) fn run_on(&mut self, ws: &str, action: Action) -> Outcome {
        self.armed_kill = None;
        if !self.workspaces.point_at(ws) {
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

    /// The keys that change how the list is drawn; any other action does nothing.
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

    /// Freezes the selected workspace, or thaws it when it is frozen.
    fn freeze(&self) -> Outcome {
        let Some(card) = self.workspaces.selected() else {
            return Outcome::Idle;
        };
        let call = if card.iceboxed {
            thaw_call(&card.ws)
        } else {
            icebox_call(&card.ws)
        };

        Outcome::Act(call)
    }

    /// The first press arms the kill of the selected workspace and the second, with nothing between, begins it.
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
        let notice = format!("press d again to kill {ws}; unsaved work is lost");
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

fn restart_card(card: &Card) -> Outcome {
    if card.iceboxed {
        return Outcome::Notice(format!("{} is frozen; thaw it first", card.ws));
    }
    Outcome::Act(relaunch_call(&card.ws))
}

#[cfg(test)]
mod tests {
    use crate::controller::{MORE_COMMAND, TOGGLE_SIDEBAR_COMMAND};
    use std::sync::LazyLock;
    use std::time::{Duration, Instant};

    use ob_browser::{Backing, SlotAction};
    use ob_gui_api::{
        Action, Activity, Card, Command, Key, Modifiers, Target, WORKSPACE_LIST, Workspaces,
        action_commands,
    };
    use ob_gui_views::{
        button_press_call, icebox_call, kill_call, relaunch_call, start_call, thaw_call,
    };
    use pretty_assertions::assert_eq;

    use super::{Controller, Leader, Outcome};
    use crate::workspace_list::ListState;

    fn key(name: &str, modifiers: Modifiers) -> Key {
        Key {
            name: name.to_owned(),
            modifiers,
        }
    }

    fn controller() -> Controller {
        let cards = ["a", "b", "c"]
            .iter()
            .map(|ws| Card {
                ws: (*ws).to_owned(),
                activity: Activity::Idle,
                claims: Vec::new(),
                iceboxed: false,
                blocked: false,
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
            title: "Top: open pull request".to_owned(),
            target: Target::Button("app/open".to_owned()),
        });
        commands.push(Command {
            title: "Browser: show or hide in the diff pane".to_owned(),
            target: Target::Button(ob_browser::TOGGLE_COMMAND.to_owned()),
        });
        Controller::new(Workspaces::new(cards), commands, true)
    }

    fn press(
        controller: &mut Controller,
        name: &str,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Outcome {
        controller.press(&key(name, modifiers), text)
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
                press(&mut controller, name, Modifiers::NONE, None),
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
            assert_eq!(press(&mut controller, name, modifiers, None), Outcome::Idle);
            assert_eq!(selected(&controller), Some(expect), "{name}");
        }
        press(&mut controller, "enter", Modifiers::NONE, None);
        assert_eq!(controller.workspaces().focused(), Some("c"));
        assert_eq!(
            press(&mut controller, "q", Modifiers::NONE, None),
            Outcome::Quit
        );
        assert_eq!(
            press(&mut controller, "c", Modifiers::CTRL, None),
            Outcome::Quit
        );
    }

    #[test]
    fn i_opens_the_item_of_the_shown_card_and_only_a_web_address() -> Result<(), String> {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), true);
        controller.apply_sidebar(&read(&[("a", "waiting-for-input")]))?;
        press(&mut controller, "g", Modifiers::NONE, None);
        let web = press(&mut controller, "i", Modifiers::NONE, None);
        let cases = [None, Some("file:///etc/passwd")];
        let refused = cases.map(|url| {
            let mut card = self::controller().workspaces().cards().first().cloned()?;
            card.face.item_url = url.map(str::to_owned);
            let mut other = Controller::new(Workspaces::new(vec![card]), Vec::new(), true);

            Some(press(&mut other, "i", Modifiers::NONE, None))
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
                Outcome::Notice("press d again to kill c; unsaved work is lost".to_owned()),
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
            press(&mut controller, "x", Modifiers::SHIFT, None),
            Outcome::Remove("a".to_owned())
        );
    }

    #[test]
    fn z_freezes_or_thaws_and_d_kills_on_a_second_press() {
        let mut controller = controller();
        let first = press(&mut controller, "d", Modifiers::NONE, None);
        let moved = press(&mut controller, "j", Modifiers::NONE, None);
        let rearmed = press(&mut controller, "d", Modifiers::NONE, None);
        let killed = press(&mut controller, "d", Modifiers::NONE, None);
        let frozen = press(&mut controller, "z", Modifiers::NONE, None);

        assert_eq!(
            (first, moved, rearmed, killed, frozen),
            (
                Outcome::Notice("press d again to kill a; unsaved work is lost".to_owned()),
                Outcome::Idle,
                Outcome::Notice("press d again to kill b; unsaved work is lost".to_owned()),
                Outcome::Act(kill_call("b")),
                Outcome::Act(icebox_call("b")),
            )
        );
    }

    #[test]
    fn n_prompts_for_a_repo_and_an_id_and_enter_starts_it() {
        let mut controller = controller();
        let typed = |controller: &mut Controller, line: &str| {
            for letter in line.chars().map(String::from) {
                press(controller, &letter, Modifiers::NONE, Some(&letter));
            }
        };

        press(&mut controller, "n", Modifiers::NONE, None);
        typed(&mut controller, "app ENG-12x");
        press(&mut controller, "backspace", Modifiers::NONE, None);
        let shown = controller.prompt().map(str::to_owned);
        let started = press(&mut controller, "enter", Modifiers::NONE, None);

        assert_eq!(
            (shown, started, controller.prompt()),
            (
                Some("app ENG-12".to_owned()),
                Outcome::Act(start_call("app", "ENG-12")),
                None
            )
        );
    }

    #[test]
    fn the_prompt_keeps_a_bad_line_and_escape_closes_it_without_a_call() {
        let mut controller = controller();
        press(&mut controller, "n", Modifiers::NONE, None);
        press(&mut controller, "x", Modifiers::NONE, Some("x"));
        let bad = press(&mut controller, "enter", Modifiers::NONE, None);
        let open = controller.prompt().map(str::to_owned);
        let quit = press(&mut controller, "q", Modifiers::NONE, Some("q"));
        let cancelled = press(&mut controller, "escape", Modifiers::NONE, None);

        assert_eq!(
            (bad, open, quit, cancelled, controller.prompt()),
            (
                Outcome::Notice("new workspace takes <repo> <id>".to_owned()),
                Some("x".to_owned()),
                Outcome::Idle,
                Outcome::Idle,
                None
            )
        );
    }

    #[test]
    fn h_and_l_walk_back_and_forward_through_the_tabs_visited() {
        let mut controller = controller();
        for name in ["enter", "j", "enter"] {
            press(&mut controller, name, Modifiers::NONE, None);
        }

        controller.set_list_keyboard(false);
        press(&mut controller, "h", Modifiers::NONE, None);
        assert_eq!(controller.workspaces().focused(), Some("b"));
        controller.set_list_keyboard(true);

        for (name, expect) in [("h", "a"), ("l", "b")] {
            assert_eq!(
                press(&mut controller, name, Modifiers::NONE, None),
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
        controller.press(&key("j", Modifiers::NONE), None);
        controller.press(&key("enter", Modifiers::NONE), None);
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
                Some(Outcome::Notice("leader: press a button key".to_owned())),
                Some(Outcome::Act(button_press_call("b", "r"))),
                None,
                Some(Outcome::Notice("leader: press a button key".to_owned())),
                Some(Outcome::Idle),
            ]
        );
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
        press(&mut controller, "h", Modifiers::NONE, None);
        assert_eq!(controller.collapsed(), false);

        controller.leader_press(&key("space", Modifiers::CTRL));
        controller.toggle_sidebar();
        assert_eq!(controller.awaiting_button(), false);
        controller.toggle_sidebar();

        toggle(&mut controller);
        let first = press(&mut controller, "z", Modifiers::NONE, None);
        assert_eq!(first, Outcome::Idle);
        assert_eq!(controller.collapsed(), false);

        press(&mut controller, "n", Modifiers::NONE, None);
        toggle(&mut controller);
        assert_eq!(controller.prompt(), None);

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
    fn neither_the_first_read_nor_an_unchanged_one_after_a_bad_read_tells_anything() {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), true);
        let waiting = read(&[("a", "waiting-for-input")]);

        assert_eq!(controller.apply_sidebar(&waiting), Ok((true, Vec::new())));
        assert_eq!(controller.apply_sidebar("not json").is_err(), true);
        assert_eq!(controller.apply_sidebar(&waiting), Ok((false, Vec::new())));
    }

    #[test]
    fn a_card_under_the_pointer_changes_group_only_after_it_leaves() -> Result<(), String> {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), true);
        let before = [("a", "burning-tokens"), ("b", "burning-tokens")];
        let after = [("a", "burning-tokens"), ("b", "waiting-for-input")];
        controller.apply_sidebar(&read(&before))?;

        assert_eq!(controller.hover("b", true), true);
        assert_eq!(controller.peek(false), Some("b"));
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
        press(&mut controller, "j", Modifiers::NONE, None);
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
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), true);
        let one = read(&[("a", "burning-tokens")]);

        assert_eq!(controller.apply_sidebar(&one), Ok((true, Vec::new())));
        assert_eq!(controller.apply_sidebar(&one), Ok((false, Vec::new())));
        assert_eq!(controller.apply_sidebar(&read(&[])), Ok((true, Vec::new())));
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
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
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
            controller.press(
                &Key {
                    name: name.to_owned(),
                    modifiers: Modifiers::NONE,
                },
                None,
            )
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
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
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

        controller.press(&group, None);
        assert_eq!(block(&controller).as_deref(), Some("web"));
        controller.press(&group, None);
        assert_eq!(block(&controller).as_deref(), Some("quiet"));

        controller.press(&group, None);
        controller.hover("a", true);
        controller.apply_sidebar(&body(serde_json::json!({"area": "docs"})))?;
        assert_eq!(block(&controller).as_deref(), Some("web"));
        controller.hover("a", false);
        assert_eq!(block(&controller).as_deref(), Some("docs"));

        controller.hover("a", true);
        controller.apply_sidebar(&body(serde_json::json!({})))?;
        assert_eq!(controller.arrangement().grouping, None);
        assert_eq!(block(&controller).as_deref(), Some("quiet"));
        Ok(())
    }

    #[test]
    fn enter_on_a_folded_head_opens_it_without_opening_a_tab() -> Result<(), String> {
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), true);
        controller.apply_sidebar(&read(&[("a", "burning-tokens")]))?;

        assert_eq!(controller.workspaces().selected().is_none(), true);
        press(&mut controller, "enter", Modifiers::NONE, None);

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
            true,
        );

        assert_eq!(
            press(&mut controller, "z", Modifiers::NONE, None),
            Outcome::Act(thaw_call("a"))
        );
    }

    #[test]
    fn the_browser_toggle_takes_the_slot_and_gives_it_back() {
        let mut controller = controller();
        let toggle = |controller: &mut Controller| {
            controller.choose(Target::Button(ob_browser::TOGGLE_COMMAND.to_owned()))
        };

        assert_eq!(
            toggle(&mut controller),
            Outcome::Slot(SlotAction::ShowBrowser(Backing::Window))
        );
        assert_eq!(toggle(&mut controller), Outcome::Slot(SlotAction::ShowDiff));
    }

    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    const TOP: &str = include_str!("../../../proto/fixtures/gui/gui-top.full.json");

    #[test]
    fn a_number_starts_a_ready_work_item_only_while_there_is_no_workspace() {
        const WORKLIST: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.full.json");
        let number = |name| key(name, Modifiers::NONE);
        let mut empty = Controller::new(Workspaces::new(Vec::new()), Vec::new(), true);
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
            .map(|body| controller.apply_sidebar(body).unwrap().0)
            .collect();

        assert_eq!(changed, [true, false, true, true]);
        assert_eq!(controller.restore(), None);
    }

    #[test]
    fn a_sidebar_read_replaces_the_list_and_closes_tabs_of_gone_workspaces() {
        let mut controller = controller();
        press(&mut controller, "enter", Modifiers::NONE, None);
        assert_eq!(controller.workspaces().tabs(), ["a".to_owned()]);

        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok((true, Vec::new())));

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

        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok((true, Vec::new())));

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
        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok((true, Vec::new())));
        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok((false, Vec::new())));

        let spent_more = SIDEBAR.replace("4000300000000", "4000300000001");

        assert_eq!(
            controller.apply_sidebar(&spent_more),
            Ok((true, Vec::new()))
        );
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
        let armed = Outcome::Notice("press d again to kill a; unsaved work is lost".to_owned());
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
                    .unwrap_or_else(|| press(&mut controller, name, Modifiers::NONE, None));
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
        let armed = Outcome::Notice("press d again to kill a; unsaved work is lost".to_owned());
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
            press(&mut controller, "d", Modifiers::NONE, None);
            controller.clock = later;

            assert_eq!(press(&mut controller, "d", Modifiers::NONE, None), expected);
        }
    }

    #[test]
    fn a_palette_key_disarms_the_kill_and_extra_modifiers_miss_the_leader() {
        let mut controller = controller().with_leader(Leader::parse("ctrl-space"));
        press(&mut controller, "d", Modifiers::NONE, None);
        controller.disarm();
        let again = press(&mut controller, "d", Modifiers::NONE, None);
        let wider = controller.leader_press(&key("space", Modifiers::CTRL.with(Modifiers::SHIFT)));

        assert_eq!(
            (again, wider),
            (
                Outcome::Notice("press d again to kill a; unsaved work is lost".to_owned()),
                None
            )
        );
    }
}
