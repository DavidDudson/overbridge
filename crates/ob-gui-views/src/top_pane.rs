//! The top pane as a [`Pane`]: worklist, lineage and buttons.
//!
//! It builds an owned [`TopView`] the shell draws. What needs the outside (open a link, refresh, press a button) is left as an
//! [`Intent`] for the shell; the pane runs and polls nothing.

use ob_gui_api::{Action, Header, Key, KeyOutcome, Modifiers, Pane, Step, key_name, resolve};
use ob_proto::gui::{Top, Worklist};

use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::slot::Slot;
use crate::top::{self, Request, Subject, Tone, openable};
use crate::worklist::{self, Query, Ready, Row, Sort, epic_text, row_key, selected_after};

/// In legend order.
const KEYSET: [Action; 9] = [
    Action::Down,
    Action::Up,
    Action::Top,
    Action::Bottom,
    Action::Enter,
    Action::Back,
    Action::Filter,
    Action::Sort,
    Action::Refresh,
];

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketView {
    pub id: String,
    pub title: String,
    /// Epic's title or key, blank when none.
    pub epic: String,
    /// p0 first.
    pub priority: Option<u8>,
    pub ready: Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopView {
    pub headline: Option<String>,
    /// In server order.
    pub lines: Vec<LineView>,
    pub buttons: Vec<ButtonView>,
    /// After filter and sort.
    pub tickets: Vec<TicketView>,
    /// Cursor index into `tickets`.
    pub selected: Option<usize>,
    pub filter: String,
    /// Keys type into the filter.
    pub editing: bool,
    pub sort: Sort,
    /// The sorts on offer: by epic only when some ticket has one.
    pub sorts: Vec<Sort>,
    /// What the server could not read, then the newest read errors.
    pub notes: Vec<String>,
}

/// How much the pane has to show, so the shell can give it only that height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    /// Lineage or buttons.
    pub links: bool,
    pub tickets: usize,
    pub notes: usize,
}

#[derive(Debug)]
pub struct TopPane {
    ws: String,
    top: Slot<Top>,
    work: Slot<Worklist>,
    query: Query,
    editing: bool,
    cursor: usize,
    cursor_key: Option<String>,
    intent: Option<Intent>,
}

impl TopPane {
    #[must_use]
    pub fn new(ws: &str) -> Self {
        Self {
            ws: ws.to_owned(),
            top: Slot::new(),
            work: Slot::new(),
            query: Query::default(),
            editing: false,
            cursor: 0,
            cursor_key: None,
            intent: None,
        }
    }

    #[must_use]
    pub fn header(&self) -> Header {
        self.top.model().map_or_default(top::header)
    }

    /// Returns whether to redraw.
    pub fn changed(&mut self, fetch: &dyn Fetch, changed: &ViewKey) -> bool {
        let shown = *changed == ViewKey::Worklist || *changed == ViewKey::Top(self.ws.clone());
        let moved = shown && {
            if *changed == ViewKey::Worklist {
                self.work.refresh(fetch, changed)
            } else {
                self.top.refresh(fetch, changed)
            }
        };
        if moved {
            self.keep_cursor();
        }

        moved
    }

    /// For opening the pane or after a refresh request.
    pub fn load(&mut self, fetch: &dyn Fetch) {
        self.top.refresh(fetch, &ViewKey::Top(self.ws.clone()));
        self.work.refresh(fetch, &ViewKey::Worklist);
        self.keep_cursor();
    }

    /// While the filter is typed, every plain key is text.
    #[must_use]
    pub const fn editing(&self) -> bool {
        self.editing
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

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.query.filter
    }

    #[must_use]
    pub fn extent(&self) -> Extent {
        Extent {
            links: self
                .top
                .model()
                .is_some_and(|top| !top.links.is_empty() || !top.buttons.is_empty()),
            tickets: self.rows().len(),
            notes: self.notes().count(),
        }
    }

    /// A click on a ticket row: select it and open it.
    pub fn pick(&mut self, index: usize) {
        self.cursor = index;
        self.cursor_key = None;
        self.keep_cursor();
        self.open_selected();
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

    pub fn sort_by(&mut self, sort: Sort) {
        self.query.sort = sort;
        self.keep_cursor();
    }

    pub const fn start_filter(&mut self) {
        self.editing = true;
    }

    pub const fn end_filter(&mut self) {
        self.editing = false;
    }

    /// The whole text of a filter field.
    pub fn set_filter(&mut self, text: &str) {
        text.clone_into(&mut self.query.filter);
        self.keep_cursor();
    }

    fn notes(&self) -> impl Iterator<Item = String> + '_ {
        self.work
            .model()
            .into_iter()
            .flat_map(|list| list.notes.iter().cloned())
            .chain(self.top.model().and_then(|model| model.message.clone()))
            .chain(self.top.error().map(str::to_owned))
            .chain(self.work.error().map(str::to_owned))
    }

    fn rows(&self) -> Vec<Row<'_>> {
        self.work
            .model()
            .map_or_default(|list| worklist::rows(list, &self.query))
    }

    /// Same ticket, else nearest index.
    fn keep_cursor(&mut self) {
        let (cursor, key) = {
            let rows = self.rows();
            let cursor = selected_after(&rows, self.cursor_key.as_deref(), self.cursor);
            (
                cursor,
                rows.get(cursor).map(|row| row_key(row.work).to_owned()),
            )
        };
        self.cursor = cursor;
        self.cursor_key = key;
    }

    fn move_cursor(&mut self, step: Step) {
        let last = self.rows().len().saturating_sub(1);
        self.cursor = match step {
            Step::Next => self.cursor.saturating_add(1).min(last),
            Step::Previous => self.cursor.saturating_sub(1),
            Step::First => 0,
            Step::Last => last,
        };
        self.cursor_key = None;
        self.keep_cursor();
    }

    fn open_selected(&mut self) {
        let url = self
            .rows()
            .get(self.cursor)
            .and_then(|row| openable(&row.work.url).map(str::to_owned));
        if let Some(url) = url {
            self.intent = Some(Intent::Open(url));
        }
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

    /// A chord or a key with no text is the shell's.
    fn type_filter(&mut self, key: &Key) -> KeyOutcome {
        let chord =
            key.modifiers.contains(Modifiers::CTRL) || key.modifiers.contains(Modifiers::ALT);
        match key.name.as_str() {
            _ if chord => return KeyOutcome::Ignored,
            "enter" | "escape" => self.editing = false,
            "backspace" => {
                self.query.filter.pop();
                self.keep_cursor();
            }
            "space" => self.type_text(" "),
            name if name.chars().count() == 1 => {
                let text = if key.modifiers.contains(Modifiers::SHIFT) {
                    name.to_uppercase()
                } else {
                    name.to_owned()
                };
                self.type_text(&text);
            }
            _other => return KeyOutcome::Ignored,
        }
        KeyOutcome::Consumed
    }

    fn type_text(&mut self, text: &str) {
        self.query.filter.push_str(text);
        self.keep_cursor();
    }

    fn act(&mut self, action: Action) {
        if let Some(step) = action.step() {
            self.move_cursor(step);
        } else if action == Action::Enter {
            self.open_selected();
        } else if action == Action::Back {
            self.query.filter.clear();
            self.keep_cursor();
        } else if action == Action::Filter {
            self.editing = true;
        } else if action == Action::Sort {
            let has_epic = self.work.model().is_some_and(worklist::has_epic);
            self.query.sort = self.query.sort.next(has_epic);
            self.keep_cursor();
        } else if action == Action::Refresh {
            self.intent = top::refresh_request(&self.ws).map(Intent::Refresh);
        }
    }
}

impl Pane<TopView> for TopPane {
    fn title(&self) -> String {
        format!("Top: {}", self.ws)
    }

    fn focus_changed(&mut self, focused: bool) {
        if !focused {
            self.editing = false;
        }
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        if self.editing {
            return self.type_filter(key);
        }
        let name = key_name(key);
        if let Some(digit) = name
            .parse::<usize>()
            .ok()
            .filter(|digit| (1..=DIGIT_BUTTONS).contains(digit))
        {
            self.press_digit(digit);
            return KeyOutcome::Consumed;
        }
        resolve(&KEYSET, &name).map_or(KeyOutcome::Ignored, |action| {
            self.act(action);
            KeyOutcome::Consumed
        })
    }

    fn view(&mut self) -> TopView {
        let rows = self.rows();
        let tickets = rows
            .iter()
            .map(|row| TicketView {
                id: row.work.id.clone(),
                title: row.work.title.clone(),
                epic: epic_text(row.work).to_owned(),
                priority: row.work.priority,
                ready: row.ready,
            })
            .collect::<Vec<_>>();
        let selected = tickets
            .len()
            .checked_sub(1)
            .map(|last| self.cursor.min(last));
        let model = self.top.model();
        let lines = model.map_or_default(top::lines);
        let buttons = model.map_or_default(top::buttons);
        let notes = self.notes().collect();
        let has_epic = self.work.model().is_some_and(worklist::has_epic);
        let sorts = [Sort::Ranked, Sort::Epic, Sort::Priority, Sort::Item]
            .into_iter()
            .filter(|sort| has_epic || *sort != Sort::Epic)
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
                })
                .collect(),
            tickets,
            selected,
            filter: self.query.filter.clone(),
            editing: self.editing,
            sort: self.query.sort,
            sorts,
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
    use crate::worklist::{Ready, Sort};

    /// Recorded server bodies by path: the process boundary this pane reads across.
    struct Recorded {
        top: &'static str,
        worklist: &'static str,
    }

    impl Fetch for Recorded {
        fn get(&self, path: &str) -> Result<String, FetchError> {
            match path {
                "/view/top/ws1" => Ok(self.top.to_owned()),
                "/view/worklist" => Ok(self.worklist.to_owned()),
                other => Err(FetchError::Unavailable(other.to_owned())),
            }
        }
    }

    const RECORDED: Recorded = Recorded {
        top: include_str!("../../../proto/fixtures/gui/gui-top.full.json"),
        worklist: include_str!("../../../proto/fixtures/gui/gui-worklist.full.json"),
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

    fn ids(pane: &mut TopPane) -> Vec<String> {
        pane.view()
            .tickets
            .into_iter()
            .map(|ticket| ticket.id)
            .collect()
    }

    #[test]
    fn the_recorded_views_give_lineage_buttons_tickets_and_notes() {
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
        assert_eq!(
            view.tickets
                .iter()
                .map(|ticket| (
                    ticket.id.as_str(),
                    ticket.epic.as_str(),
                    ticket.priority,
                    ticket.ready
                ))
                .collect::<Vec<_>>(),
            [
                ("1", "", None, Ready::Yes),
                ("2", "epic", Some(0), Ready::Wip)
            ]
        );
        assert_eq!(view.selected, Some(0));
        assert_eq!(view.notes, ["lib: not readable", "gh slow"]);
    }

    #[test]
    fn a_click_opens_its_row_presses_its_button_or_sorts() {
        let mut pane = loaded();

        pane.pick(1);
        assert_eq!(pane.view().selected, Some(1));
        assert_eq!(
            pane.take_intent(),
            Some(Intent::Open("https://example.test/2".to_owned()))
        );
        pane.open_line(9);
        assert_eq!(pane.take_intent(), None);
        pane.press(9);
        assert_eq!(pane.take_intent(), None);
        pane.press(0);
        assert!(matches!(pane.take_intent(), Some(Intent::Press(_))));
        pane.open_line(1);
        assert!(matches!(pane.take_intent(), Some(Intent::Open(_))));
        pane.sort_by(Sort::Item);
        assert_eq!(pane.view().sort, Sort::Item);
    }

    #[test]
    fn the_extent_counts_what_the_filter_leaves() {
        let mut pane = loaded();
        let shown = |pane: &TopPane| {
            let extent = pane.extent();
            (extent.links, extent.tickets, extent.notes)
        };

        assert_eq!(shown(&pane), (true, 2, 2));
        pane.set_filter("second");
        assert_eq!(shown(&pane), (true, 1, 2));
        assert_eq!(pane.view().sorts.len(), 4);
    }

    #[test]
    fn keys_move_the_cursor_open_the_ticket_and_ask_for_a_refresh() {
        let mut pane = loaded();

        press(&mut pane, "j");
        press(&mut pane, "j");
        assert_eq!(pane.view().selected, Some(1));
        press(&mut pane, "enter");
        assert_eq!(
            pane.take_intent(),
            Some(Intent::Open("https://example.test/2".to_owned()))
        );
        assert_eq!(pane.take_intent(), None);
        press(&mut pane, "g");
        assert_eq!(pane.view().selected, Some(0));
        press(&mut pane, "r");
        assert_eq!(
            pane.take_intent(),
            Some(Intent::Refresh(Request {
                method: "POST",
                path: "/refresh/top/ws1".to_owned()
            }))
        );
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
    fn the_filter_narrows_the_tickets_and_escape_clears_it() {
        let mut pane = loaded();

        press(&mut pane, "/");
        for name in ["e", "p", "i", "c"] {
            press(&mut pane, name);
        }
        assert_eq!(press(&mut pane, "q"), KeyOutcome::Consumed);
        let chord = Key {
            name: "w".to_owned(),
            modifiers: Modifiers::CTRL,
        };
        assert_eq!(pane.key(&chord), KeyOutcome::Ignored);
        assert_eq!(press(&mut pane, "tab"), KeyOutcome::Ignored);
        press(&mut pane, "backspace");
        press(&mut pane, "enter");
        let view = pane.view();
        assert_eq!((view.filter.as_str(), view.editing), ("epic", false));
        assert_eq!(ids(&mut pane), ["2"]);
        press(&mut pane, "escape");
        assert_eq!(ids(&mut pane), ["1", "2"]);
    }

    #[test]
    fn the_sort_key_reorders_and_the_cursor_stays_on_its_ticket() {
        let mut pane = loaded();

        press(&mut pane, "j");
        press(&mut pane, "s");
        press(&mut pane, "s");
        let view = pane.view();
        assert_eq!(view.sort, Sort::Priority);
        assert_eq!(ids(&mut pane), ["2", "1"]);
        assert_eq!(pane.view().selected, Some(0));
    }

    #[test]
    fn a_failed_read_keeps_the_last_tickets_and_shows_the_error() {
        let mut pane = loaded();
        let down = Recorded {
            top: "",
            worklist: "not json",
        };

        assert!(pane.changed(&down, &ViewKey::Worklist));
        assert!(!pane.changed(&down, &ViewKey::Top("other".to_owned())));
        let view = pane.view();
        assert_eq!(view.tickets.len(), 2);
        assert_eq!(view.notes.len(), 3);
    }
}
