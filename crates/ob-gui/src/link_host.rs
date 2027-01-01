//! What the window hears from the server and from commands: the list stream, what it last said, and
//! the asks to show a workspace. The shell carries out its effects (`link_glue.rs`).

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Instant, SystemTime};

use gpui::Task;
use jiff::tz::TimeZone;
use ob_proto::gui::Components;

use super::focus_host::FocusChannel;
use crate::server_link::ServerLink;
use crate::status_bar::Server;
use crate::worker::{Link, Signal};
use crate::workspace_list::ListState;

/// What the shell does for a signal of the list stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    /// The server that was older may be another one when it is back.
    ForgetOlderServer,
    /// The server went away or came back.
    SetDown(bool),
}

pub(super) struct LinkHost {
    /// How the list's change stream stands.
    pub(super) server: ServerLink,
    /// When the stream last sent a frame, which the status bar's tooltip reads as it opens.
    pub(super) heard: Rc<Cell<Option<Instant>>>,
    pub(super) stream: Option<(Link, Task<()>)>,
    /// Why the workspace list cannot be filled: the server is away, replied badly or was never named.
    pub(super) list: ListState,
    pub(super) apps: Option<u32>,
    pub(super) components: Option<Rc<Components>>,
    pub(super) focus: FocusChannel,
}

impl LinkHost {
    pub(super) fn new(
        sock: Option<&Path>,
        stream: Option<(Link, Task<()>)>,
        focus: FocusChannel,
    ) -> Self {
        let server = sock.map_or(Server::Disconnected, |_| Server::Connecting);
        let list = sock.map_or_else(
            || {
                ListState::Failed(
                    "No server: OB_GUI_SOCKET is unset, start the window with `overbridge gui`"
                        .to_owned(),
                )
            },
            |_| ListState::Loading,
        );

        Self {
            server: ServerLink::new(server),
            heard: Rc::default(),
            stream,
            list,
            apps: None,
            components: None,
            focus,
        }
    }

    pub(super) const fn state(&self) -> Server {
        self.server.state()
    }

    pub(super) const fn down(&self) -> bool {
        self.server.down()
    }

    pub(super) fn explanation(&self, zone: &TimeZone) -> String {
        self.server.explanation(zone)
    }

    pub(super) fn tries(&self) -> String {
        self.server.tries()
    }

    /// A frame alone has no effect, since only a tooltip shows its time.
    pub(super) fn signal(
        &mut self,
        signal: Signal,
        at: Instant,
        now: SystemTime,
    ) -> impl Iterator<Item = Effect> + use<> {
        match signal {
            Signal::Frame => self.heard.set(Some(at)),
            Signal::Opened => self.components = None,
            Signal::Closed => {}
        }
        let forget = (signal == Signal::Closed).then_some(Effect::ForgetOlderServer);
        let down = self
            .server
            .apply(signal, now)
            .then(|| Effect::SetDown(self.down()));

        forget.into_iter().chain(down)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Instant, SystemTime};

    use pretty_assertions::assert_eq;

    use super::{Effect, FocusChannel, LinkHost};
    use crate::worker::Signal;

    #[test]
    fn a_stream_asks_the_shell_only_for_what_changed() {
        let mut link = LinkHost::new(None, None, FocusChannel::default());
        let at = Instant::now();

        let effects = [
            Signal::Opened,
            Signal::Opened,
            Signal::Frame,
            Signal::Closed,
        ]
        .map(|signal| {
            link.signal(signal, at, SystemTime::UNIX_EPOCH)
                .collect::<Vec<_>>()
        });

        assert_eq!(
            effects,
            [
                vec![Effect::SetDown(false)],
                vec![],
                vec![],
                vec![Effect::ForgetOlderServer, Effect::SetDown(true)],
            ]
        );
    }
}
