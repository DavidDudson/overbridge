//! No window types. The pane never blocks: a key only queues a [`Command`] for the commands thread, and a read arrives as an
//! [`Event`] the shell hands to [`TopHost::apply`].

use std::sync::mpsc;

use ob_gui_api::{Header, Key, KeyOutcome, Pane as _};
use ob_gui_views::{Extent, Fetch, FetchError, Intent, Sort, TopPane, TopView};

use crate::actions::DOWN;
use crate::worker::{Command, Event};

/// Answers the pane as if it were the fetch.
pub(crate) struct Prefetched {
    pub(crate) path: String,
    pub(crate) body: Result<String, FetchError>,
}

impl Fetch for Prefetched {
    fn get(&self, path: &str) -> Result<String, FetchError> {
        if path == self.path {
            self.body.clone()
        } else {
            Err(FetchError::Unavailable(path.to_owned()))
        }
    }
}

/// What a pointer picked in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Click {
    Line(usize),
    Ticket(usize),
    Button(usize),
    Sort(Sort),
}

pub(crate) struct TopHost {
    ws: String,
    pane: TopPane,
    commands: Option<mpsc::Sender<Command>>,
    note: Option<String>,
    down: bool,
}

impl TopHost {
    /// `commands` is none when no server socket was named.
    pub(crate) fn new(ws: &str, commands: Option<mpsc::Sender<Command>>) -> Self {
        let note = commands
            .is_none()
            .then(|| "No server: the launcher did not set OB_GUI_SOCKET".to_owned());

        Self {
            ws: ws.to_owned(),
            pane: TopPane::new(ws),
            commands,
            note,
            down: false,
        }
    }

    pub(crate) fn set_down(&mut self, down: bool) {
        self.down = down;
        if !down && self.note.as_deref() == Some(DOWN) {
            self.note = None;
        }
    }

    pub(crate) fn ws(&self) -> &str {
        &self.ws
    }

    /// For a button chosen outside the pane, such as from the palette.
    pub(crate) fn press(&mut self, button: &str) {
        self.note = self.send(Command::Press(button.to_owned()));
    }

    pub(crate) fn header(&self) -> Header {
        self.pane.header()
    }

    pub(crate) const fn editing(&self) -> bool {
        self.pane.editing()
    }

    pub(crate) fn focus_changed(&mut self, focused: bool) {
        ob_gui_api::Pane::focus_changed(&mut self.pane, focused);
    }

    /// The shell redraws after a key whatever came of it.
    pub(crate) fn key(&mut self, key: &Key) -> KeyOutcome {
        let outcome = self.pane.key(key);
        self.carry_out();

        outcome
    }

    pub(crate) fn click(&mut self, click: Click) {
        match click {
            Click::Line(index) => self.pane.open_line(index),
            Click::Ticket(index) => self.pane.pick(index),
            Click::Button(index) => self.pane.press(index),
            Click::Sort(sort) => self.pane.sort_by(sort),
        }
        self.carry_out();
    }

    pub(crate) fn headline(&self) -> Option<String> {
        self.pane.headline()
    }

    pub(crate) fn filter(&self) -> &str {
        self.pane.filter()
    }

    pub(crate) const fn start_filter(&mut self) {
        self.pane.start_filter();
    }

    pub(crate) const fn end_filter(&mut self) {
        self.pane.end_filter();
    }

    pub(crate) fn set_filter(&mut self, text: &str) {
        self.pane.set_filter(text);
    }

    /// With the shell's own note.
    pub(crate) fn extent(&self) -> Extent {
        let extent = self.pane.extent();

        Extent {
            notes: extent
                .notes
                .saturating_add(usize::from(self.note.is_some())),
            ..extent
        }
    }

    fn carry_out(&mut self) {
        if let Some(intent) = self.pane.take_intent() {
            self.note = self.send(match intent {
                Intent::Open(url) => Command::Open(url),
                Intent::Refresh(request) => Command::Refresh(request),
                Intent::Press(button) => Command::Press(button),
            });
        }
    }

    /// Returns the note to show when it could not be queued.
    fn send(&self, command: Command) -> Option<String> {
        if self.down && !matches!(command, Command::Open(_)) {
            return Some(DOWN.to_owned());
        }
        match &self.commands {
            Some(commands) if commands.send(command).is_ok() => None,
            Some(_) => Some("The worker stopped".to_owned()),
            None => Some("No server: the launcher did not set OB_GUI_SOCKET".to_owned()),
        }
    }

    /// Returns whether to redraw: only when a read changed what is shown or a note came.
    pub(crate) fn apply(&mut self, event: Event) -> bool {
        match event {
            Event::Read(key, body) => {
                let fetch = Prefetched {
                    path: key.path(),
                    body,
                };

                self.pane.changed(&fetch, &key)
            }
            Event::Note(text) => {
                let moved = self.note.as_deref() != Some(text.as_str());
                self.note = Some(text);

                moved
            }
            // Only the list's worker sends these, and the shell takes them.
            Event::Stream(_)
            | Event::Stale(_)
            | Event::ChecksStale { .. }
            | Event::AppLogs
            | Event::Focus
            | Event::ServerOlder(_) => false,
        }
    }

    /// With the shell's own line.
    pub(crate) fn view(&mut self) -> (TopView, Option<&str>) {
        (self.pane.view(), self.note.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use ob_gui_views::{Request, ViewKey};
    use pretty_assertions::assert_eq;

    use super::*;

    const TOP: &str = include_str!("../../../proto/fixtures/gui/gui-top.full.json");
    const WORKLIST: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.full.json");

    fn press(host: &mut TopHost, name: &str) -> KeyOutcome {
        host.key(&Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        })
    }

    fn loaded() -> (TopHost, mpsc::Receiver<Command>) {
        let (commands, queued) = mpsc::channel();
        let mut host = TopHost::new("ws1", Some(commands));
        assert!(host.apply(Event::Read(
            ViewKey::Top("ws1".to_owned()),
            Ok(TOP.to_owned())
        )));
        assert!(host.apply(Event::Read(ViewKey::Worklist, Ok(WORKLIST.to_owned()))));

        (host, queued)
    }

    #[test]
    fn reads_fill_the_pane_and_an_unchanged_read_does_not_redraw() {
        let (mut host, _queued) = loaded();

        assert_eq!(host.view().0.tickets.len(), 2);
        assert_eq!(
            host.apply(Event::Read(ViewKey::Worklist, Ok(WORKLIST.to_owned()))),
            false
        );
        assert_eq!(
            host.apply(Event::Read(
                ViewKey::Top("other".to_owned()),
                Ok(TOP.to_owned())
            )),
            false
        );
    }

    #[test]
    fn keys_queue_open_refresh_and_press_for_the_worker() {
        let (mut host, queued) = loaded();

        press(&mut host, "j");
        press(&mut host, "j");
        press(&mut host, "enter");
        press(&mut host, "r");
        press(&mut host, "1");

        assert_eq!(
            queued.try_iter().collect::<Vec<_>>(),
            [
                Command::Open("https://example.test/2".to_owned()),
                Command::Refresh(Request {
                    method: "POST",
                    path: "/refresh/top/ws1".to_owned()
                }),
                Command::Press("app/open".to_owned()),
            ]
        );
    }

    #[test]
    fn a_failed_read_keeps_the_tickets_and_shows_the_error_and_a_note_shows_once() {
        let (mut host, _queued) = loaded();
        let down = FetchError::Unavailable("socket closed".to_owned());

        assert!(host.apply(Event::Read(ViewKey::Worklist, Err(down))));
        let (view, _) = host.view();
        assert_eq!(view.tickets.len(), 2);
        assert!(view.notes.iter().any(|note| note.contains("socket closed")));

        assert!(host.apply(Event::Note("opened x".to_owned())));
        assert_eq!(host.apply(Event::Note("opened x".to_owned())), false);
        assert_eq!(host.view().1, Some("opened x"));
    }

    #[test]
    fn a_down_server_queues_no_press_but_still_opens_links() {
        let (mut host, queued) = loaded();
        host.set_down(true);

        press(&mut host, "j");
        press(&mut host, "j");
        press(&mut host, "enter");
        press(&mut host, "1");

        assert_eq!(
            queued.try_iter().collect::<Vec<_>>(),
            [Command::Open("https://example.test/2".to_owned())]
        );
        assert_eq!(host.view().1, Some("server disconnected"));

        host.set_down(false);
        assert_eq!(host.view().1, None);
    }

    #[test]
    fn without_a_socket_a_press_says_so_instead_of_doing_nothing() {
        let mut host = TopHost::new("ws1", None);

        press(&mut host, "r");

        assert_eq!(
            host.view().1,
            Some("No server: the launcher did not set OB_GUI_SOCKET")
        );
    }
}
