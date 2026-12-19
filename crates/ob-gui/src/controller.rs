//! What a key press does to the window's state: pure, so the bindings are tested without a window.

use ob_gui_api::{
    Action, Command, Key, Palette, Step, Target, WORKSPACE_LIST, Workspaces, key_name, resolve,
};

/// What the window must do after a key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Redraw or nothing: the state already changed.
    Idle,
    Quit,
    /// A top-panel button was chosen; its `<repo>/<id>` key.
    Press(String),
}

const OPEN_PALETTE: &str = "ctrl-k";

pub(crate) struct Controller {
    workspaces: Workspaces,
    commands: Vec<Command>,
    palette: Option<Palette>,
}

impl Controller {
    pub(crate) const fn new(workspaces: Workspaces, commands: Vec<Command>) -> Self {
        Self {
            workspaces,
            commands,
            palette: None,
        }
    }

    pub(crate) const fn workspaces(&self) -> &Workspaces {
        &self.workspaces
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
            self.palette = Some(Palette::new(self.commands.clone()));
            return Outcome::Idle;
        }
        resolve(&WORKSPACE_LIST, &name).map_or(Outcome::Idle, |action| self.run(action))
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
        }
        Outcome::Idle
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{
        Activity, Card, Command, Key, Modifiers, Target, WORKSPACE_LIST, Workspaces,
        action_commands,
    };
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
        Controller::new(Workspaces::new(cards), commands)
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
