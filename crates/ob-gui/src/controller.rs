//! What a key press does to the window's state: pure, so the bindings are tested without a window.

use ob_browser::{DiffSlot, SlotAction, TOGGLE_COMMAND};
use ob_gui_api::{
    Action, Command, Key, Palette, Step, Target, WORKSPACE_LIST, Workspaces, key_name, resolve,
};
use ob_gui_views::{ActionCall, icebox_call, kill_call, thaw_call};
use ob_proto::gui::{Sidebar, Top};

use crate::sidebar;

/// What the window must do after a key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Redraw or nothing: the state already changed.
    Idle,
    Quit,
    /// A top-panel button was chosen; its `<repo>/<id>` key.
    Press(String),
    /// The browser took the diff pane's slot or gave it back; the shell carries it out.
    Slot(SlotAction),
    /// An action for obd to carry out; the shell posts it.
    Act(ActionCall),
    /// A line to show the user: a kill waiting for its second press.
    Notice(String),
}

const OPEN_PALETTE: &str = "ctrl-k";

pub(crate) struct Controller {
    workspaces: Workspaces,
    commands: Vec<Command>,
    /// The focused workspace's top-panel buttons, as the server last told them.
    buttons: Vec<Command>,
    palette: Option<Palette>,
    slot: DiffSlot,
    /// The workspace whose kill the last key armed; any other key disarms it.
    armed_kill: Option<String>,
}

impl Controller {
    /// `window_available` is whether a compositor adapter can place the browser's window over the slot.
    pub(crate) const fn new(
        workspaces: Workspaces,
        commands: Vec<Command>,
        window_available: bool,
    ) -> Self {
        Self {
            workspaces,
            commands,
            buttons: Vec::new(),
            palette: None,
            slot: DiffSlot::new(window_available),
            armed_kill: None,
        }
    }

    pub(crate) const fn workspaces(&self) -> &Workspaces {
        &self.workspaces
    }

    /// Takes in a `GET /view/sidebar` body: the list is replaced and tabs of workspaces that are gone close. A body that is not
    /// a sidebar leaves the list as it was and says why.
    pub(crate) fn apply_sidebar(&mut self, body: &str) -> Result<(), String> {
        let sidebar: Sidebar = serde_json::from_str(body).map_err(|error| error.to_string())?;
        self.workspaces.replace(sidebar::cards(&sidebar, None));

        Ok(())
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

    /// Focus the tab at `index` (0-based).
    pub(crate) fn goto_tab(&mut self, index: usize) {
        self.workspaces.focus_tab(index);
    }

    pub(crate) const fn palette(&self) -> Option<&Palette> {
        self.palette.as_ref()
    }

    /// Apply one key press; `text` is what the press types, when it types anything.
    pub(crate) fn press(&mut self, key: &Key, text: Option<&str>) -> Outcome {
        let name = key_name(key);
        if self.palette.is_some() {
            return self.press_in_palette(&name, text);
        }
        if name == OPEN_PALETTE {
            self.palette = Some(Palette::new(
                self.commands.iter().chain(&self.buttons).cloned().collect(),
            ));
            return Outcome::Idle;
        }
        let action = resolve(&WORKSPACE_LIST, &name);
        if action != Some(Action::Delete) {
            self.armed_kill = None;
        }
        action.map_or(Outcome::Idle, |action| self.run(action))
    }

    fn press_in_palette(&mut self, name: &str, text: Option<&str>) -> Outcome {
        let Some(palette) = self.palette.as_mut() else {
            return Outcome::Idle;
        };
        match name {
            "escape" => self.palette = None,
            "enter" => {
                let target = palette.chosen().map(|command| command.target.clone());
                self.palette = None;
                return target.map_or(Outcome::Idle, |target| self.choose(target));
            }
            "down" => palette.highlight(Step::Next),
            "up" => palette.highlight(Step::Previous),
            "backspace" => {
                let mut query = palette.query().to_owned();
                query.pop();
                palette.set_query(&query);
            }
            _ => {
                if let Some(typed) =
                    text.filter(|typed| typed.chars().all(|letter| !letter.is_control()))
                {
                    let query = format!("{}{typed}", palette.query());
                    palette.set_query(&query);
                }
            }
        }
        Outcome::Idle
    }

    fn choose(&mut self, target: Target) -> Outcome {
        match target {
            Target::Action(action) => self.run(action),
            Target::Button(key) if key == TOGGLE_COMMAND => Outcome::Slot(self.slot.toggle()),
            Target::Button(key) => Outcome::Press(key),
        }
    }

    fn run(&mut self, action: Action) -> Outcome {
        if let Some(step) = action.step() {
            self.workspaces.select(step);
        } else if action == Action::Enter {
            self.workspaces.open_selected();
        } else if action == Action::Quit {
            return Outcome::Quit;
        } else if action == Action::Freeze {
            return self.freeze();
        } else if action == Action::Delete {
            return self.kill();
        }
        Outcome::Idle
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
        if self.armed_kill.take().as_deref() == Some(ws.as_str()) {
            return Outcome::Act(kill_call(&ws));
        }
        let notice = format!("press d again to kill {ws}; unsaved work is lost");
        self.armed_kill = Some(ws);

        Outcome::Notice(notice)
    }
}

#[cfg(test)]
mod tests {
    use ob_browser::{Backing, SlotAction};
    use ob_gui_api::{
        Activity, Card, Command, Key, Modifiers, Target, WORKSPACE_LIST, Workspaces,
        action_commands,
    };
    use ob_gui_views::{icebox_call, kill_call, thaw_call};
    use pretty_assertions::assert_eq;

    use super::{Controller, Outcome};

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
    fn z_on_a_frozen_workspace_thaws_it() {
        let mut controller = Controller::new(
            Workspaces::new(vec![Card {
                ws: "a".to_owned(),
                activity: Activity::Idle,
                claims: Vec::new(),
                iceboxed: true,
                blocked: false,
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
    fn the_palette_filters_runs_an_action_and_closes() {
        let mut controller = controller();
        press(&mut controller, "k", Modifiers::CTRL, None);
        assert!(controller.palette().is_some());
        for (name, text) in [("l", "l"), ("a", "a"), ("s", "s")] {
            press(&mut controller, name, Modifiers::NONE, Some(text));
        }
        assert_eq!(
            controller
                .palette()
                .map(|palette| palette.query().to_owned()),
            Some("las".to_owned())
        );
        press(&mut controller, "enter", Modifiers::NONE, None);
        assert!(controller.palette().is_none());
        assert_eq!(selected(&controller), Some("c"));
    }

    #[test]
    fn the_palette_edits_its_query_and_a_button_choice_is_pressed() {
        let mut controller = controller();
        press(&mut controller, "k", Modifiers::CTRL, None);
        press(&mut controller, "t", Modifiers::NONE, Some("t"));
        press(&mut controller, "x", Modifiers::NONE, Some("x"));
        press(&mut controller, "backspace", Modifiers::NONE, None);
        assert_eq!(
            controller
                .palette()
                .map(|palette| palette.query().to_owned()),
            Some("t".to_owned())
        );
        press(&mut controller, "down", Modifiers::NONE, None);
        press(&mut controller, "up", Modifiers::NONE, None);
        press(&mut controller, "o", Modifiers::NONE, Some("op"));
        let outcome = press(&mut controller, "enter", Modifiers::NONE, None);
        assert_eq!(outcome, Outcome::Press("app/open".to_owned()));
    }

    #[test]
    fn the_browser_toggle_takes_the_slot_and_gives_it_back() {
        let mut controller = controller();
        let toggle = |controller: &mut Controller| {
            press(controller, "k", Modifiers::CTRL, None);
            press(controller, "b", Modifiers::NONE, Some("browser"));
            press(controller, "enter", Modifiers::NONE, None)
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
    fn a_sidebar_read_replaces_the_list_and_closes_tabs_of_gone_workspaces() {
        let mut controller = controller();
        press(&mut controller, "enter", Modifiers::NONE, None);
        assert_eq!(controller.workspaces().tabs(), ["a".to_owned()]);

        assert_eq!(controller.apply_sidebar(SIDEBAR), Ok(()));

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
        press(&mut controller, "k", Modifiers::CTRL, None);
        press(&mut controller, "b", Modifiers::NONE, Some("button"));
        let outcome = press(&mut controller, "enter", Modifiers::NONE, None);

        assert_eq!(outcome, Outcome::Press("app/open".to_owned()));
    }

    #[test]
    fn escape_closes_the_palette_without_running_anything() {
        let mut controller = controller();
        press(&mut controller, "k", Modifiers::CTRL, None);
        press(&mut controller, "escape", Modifiers::NONE, None);
        assert!(controller.palette().is_none());
        assert_eq!(selected(&controller), Some("a"));
        assert_eq!(
            press(&mut controller, "enter", Modifiers::NONE, None),
            Outcome::Idle
        );
    }
}
