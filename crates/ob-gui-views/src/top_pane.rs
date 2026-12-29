//! The top pane as a [`Pane`]: lineage and buttons.
//!
//! It builds an owned [`TopView`] the shell draws. What needs the outside (open a link, refresh, press a button) is left as an
//! [`Intent`] for the shell; the pane runs and polls nothing.

use ob_gui_api::{Action, Header, Key, KeyOutcome, Pane, key_name, resolve};
use ob_proto::gui::Top;

use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::slot::Slot;
use crate::top::{self, Request, Subject, Tone};

/// In legend order.
const KEYSET: [Action; 1] = [Action::Refresh];

/// Digit keys press at most this many buttons.
const DIGIT_BUTTONS: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    Open(String),
    /// Then read the pane's views again.
    Refresh(Request),
    /// `<repo>/<id>` of the configured button.
    Press(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineView {
    pub subject: Subject,
    pub label: String,
    pub tone: Tone,
    /// A PR's status in a word.
    pub state: Option<&'static str>,
    pub badges: Vec<String>,
    /// Opens a link.
    pub openable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonView {
    /// The digit that presses it.
    pub digit: Option<usize>,
    pub text: String,
    /// From the button's status command.
    pub color: Option<String>,
    /// Drawn before the lineage.
    pub left: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopView {
    pub headline: Option<String>,
    pub lines: Vec<LineView>,
    pub buttons: Vec<ButtonView>,
    /// What the server could not read, then the pane's read error.
    pub notes: Vec<String>,
}

#[derive(Debug)]
pub struct TopPane {
    ws: String,
    top: Slot<Top>,
    intent: Option<Intent>,
}

impl TopPane {
    #[must_use]
    pub fn new(ws: &str) -> Self {
        Self {
            ws: ws.to_owned(),
            top: Slot::new(),
            intent: None,
        }
    }

    #[must_use]
    pub fn header(&self) -> Header {
        self.top.model().map_or_default(top::header)
    }

    #[must_use]
    pub const fn loaded(&self) -> bool {
        self.top.model().is_some()
    }

    /// Returns whether to redraw.
    pub fn changed(&mut self, fetch: &dyn Fetch, changed: &ViewKey) -> bool {
        *changed == ViewKey::Top(self.ws.clone()) && self.top.refresh(fetch, changed)
    }

    /// For opening the pane or after a refresh request.
    pub fn load(&mut self, fetch: &dyn Fetch) {
        self.top.refresh(fetch, &ViewKey::Top(self.ws.clone()));
    }

    /// A request is held until taken and a newer one replaces it, so the shell takes it after every key.
    pub const fn take_intent(&mut self) -> Option<Intent> {
        self.intent.take()
    }

    /// The server's line about the workspace, for a header with no title of its own.
    #[must_use]
    pub fn headline(&self) -> Option<String> {
        self.top.model().and_then(|model| model.headline.clone())
    }

    /// Whether there is lineage or a button to draw.
    #[must_use]
    pub fn has_row(&self) -> bool {
        self.top
            .model()
            .is_some_and(|top| !top.links.is_empty() || !top.buttons.is_empty())
    }

    /// A click on a lineage line.
    pub fn open_line(&mut self, index: usize) {
        let url = self.top.model().and_then(|model| {
            top::lines(model)
                .get(index)
                .and_then(|line| line.url.map(str::to_owned))
        });
        if let Some(url) = url {
            self.intent = Some(Intent::Open(url));
        }
    }

    /// A click on a configured button.
    pub fn press(&mut self, index: usize) {
        self.press_digit(index.saturating_add(1));
    }

    /// Asks the server to rerun every button's status and reread the PRs.
    pub fn force_refresh(&mut self) {
        self.intent = top::forced_refresh_request(&self.ws).map(Intent::Refresh);
    }

    fn press_digit(&mut self, digit: usize) {
        let key = self
            .top
            .model()
            .and_then(|model| model.buttons.get(digit.saturating_sub(1)))
            .map(|button| button.key.clone());
        if let Some(key) = key {
            self.intent = Some(Intent::Press(key));
        }
    }
}

impl Pane<TopView> for TopPane {
    fn title(&self) -> String {
        format!("Top: {}", self.ws)
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if let Some(digit) = name
            .parse::<usize>()
            .ok()
            .filter(|digit| (1..=DIGIT_BUTTONS).contains(digit))
        {
            self.press_digit(digit);
            return KeyOutcome::Consumed;
        }
        resolve(&KEYSET, &name).map_or(KeyOutcome::Ignored, |_refresh| {
            self.intent = top::refresh_request(&self.ws).map(Intent::Refresh);
            KeyOutcome::Consumed
        })
    }

    fn view(&mut self) -> TopView {
        let model = self.top.model();
        let lines = model.map_or_default(top::lines);
        let buttons = model.map_or_default(top::buttons);
        let notes = model
            .and_then(|model| model.message.clone())
            .into_iter()
            .chain(self.top.error().map(str::to_owned))
            .collect();

        TopView {
            headline: model.and_then(|model| model.headline.clone()),
            lines: lines
                .into_iter()
                .map(|line| LineView {
                    subject: line.subject,
                    label: line.label,
                    tone: line.tone,
                    state: line.state,
                    badges: line.badges,
                    openable: line.url.is_some(),
                })
                .collect(),
            buttons: buttons
                .into_iter()
                .enumerate()
                .map(|(index, button)| ButtonView {
                    digit: index.checked_add(1).filter(|digit| *digit <= DIGIT_BUTTONS),
                    text: button.text,
                    color: button.color.map(str::to_owned),
                    left: button.left,
                })
                .collect(),
            notes,
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane as _};
    use pretty_assertions::assert_eq;

    use super::{Intent, TopPane};
    use crate::fetch::{Fetch, FetchError};
    use crate::key::ViewKey;
    use crate::top::{Request, Subject, Tone};

    /// Recorded server bodies by path: the process boundary this pane reads across.
    struct Recorded {
        top: &'static str,
    }

    impl Fetch for Recorded {
        fn get(&self, path: &str) -> Result<String, FetchError> {
            match path {
                "/view/top/ws1" => Ok(self.top.to_owned()),
                other => Err(FetchError::Unavailable(other.to_owned())),
            }
        }
    }

    const RECORDED: Recorded = Recorded {
        top: include_str!("../../../proto/fixtures/gui/gui-top.full.json"),
    };

    fn loaded() -> TopPane {
        let mut pane = TopPane::new("ws1");
        pane.load(&RECORDED);
        pane
    }

    fn press(pane: &mut TopPane, name: &str) -> KeyOutcome {
        pane.key(&Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        })
    }

    #[test]
    fn the_recorded_view_gives_lineage_buttons_and_the_server_note() {
        let view = loaded().view();

        assert_eq!(view.headline.as_deref(), Some("ENG-1 do it"));
        assert_eq!(
            view.lines
                .iter()
                .map(|line| (line.subject, line.label.as_str(), line.tone, line.openable))
                .collect::<Vec<_>>(),
            [
                (
                    Subject::Item,
                    "ENG-1 (In Progress): do it",
                    Tone::Muted,
                    true
                ),
                (Subject::Pr, "app#7", Tone::Warn, true),
            ]
        );
        assert_eq!(
            view.buttons
                .iter()
                .map(|button| (button.digit, button.text.as_str(), button.color.as_deref()))
                .collect::<Vec<_>>(),
            [(Some(1), "open", Some("green"))]
        );
        assert_eq!(view.notes, ["gh slow"]);
    }

    #[test]
    fn a_button_takes_the_side_the_server_names() {
        let view = loaded().view();

        assert_eq!(
            view.buttons
                .iter()
                .map(|button| button.left)
                .collect::<Vec<_>>(),
            [true]
        );
    }

    #[test]
    fn a_click_opens_its_line_or_presses_its_button() {
        let mut pane = loaded();

        pane.open_line(9);
        assert_eq!(pane.take_intent(), None);
        pane.press(9);
        assert_eq!(pane.take_intent(), None);
        pane.press(0);
        assert!(matches!(pane.take_intent(), Some(Intent::Press(_))));
        pane.open_line(1);
        assert!(matches!(pane.take_intent(), Some(Intent::Open(_))));
    }

    #[test]
    fn the_refresh_key_asks_for_a_refresh() {
        let mut pane = loaded();

        press(&mut pane, "r");
        assert_eq!(
            pane.take_intent(),
            Some(Intent::Refresh(Request {
                method: "POST",
                path: "/refresh/top/ws1".to_owned()
            }))
        );
        assert_eq!(pane.take_intent(), None);
        assert_eq!(press(&mut pane, "j"), KeyOutcome::Ignored);
    }

    #[test]
    fn a_digit_presses_that_button_and_a_missing_one_does_nothing() {
        let mut pane = loaded();

        assert_eq!(press(&mut pane, "2"), KeyOutcome::Consumed);
        assert_eq!(pane.take_intent(), None);
        press(&mut pane, "1");
        assert_eq!(
            pane.take_intent(),
            Some(Intent::Press("app/open".to_owned()))
        );
        assert_eq!(press(&mut pane, "q"), KeyOutcome::Ignored);
    }

    #[test]
    fn a_failed_read_keeps_the_last_lines_and_notes_the_error() {
        let mut pane = loaded();
        let down = Recorded { top: "not json" };

        assert!(pane.changed(&down, &ViewKey::Top("ws1".to_owned())));
        assert!(!pane.changed(&down, &ViewKey::Top("other".to_owned())));
        let view = pane.view();
        assert_eq!(view.lines.len(), 2);
        assert_eq!(view.notes.len(), 2);
    }
}
