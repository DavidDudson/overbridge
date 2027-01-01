//! How the window asks the server: its connection, the actions it posts and the stub that stands in
//! for both.

use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::actions::Actions;
use crate::daemon::Daemon;

pub(super) struct Reach {
    pub(super) daemon: Option<Daemon>,
    /// The window's own actions, posted on the event thread.
    pub(super) actions: Actions,
    /// The actions its tabs post off the event thread.
    pub(super) tab_actions: Arc<Mutex<Actions>>,
    /// Dropping it removes its socket.
    pub(super) stub: Option<ob_gui_fixture::Server>,
}

impl Reach {
    /// A stub window's tabs never send the root's token.
    pub(super) fn new(root: &Path, daemon: Option<Daemon>, stubbed: bool) -> Self {
        let mut tab_actions = Actions::new(root.to_owned(), daemon.clone());
        if stubbed {
            tab_actions.use_stub();
        }

        Self {
            actions: Actions::new(root.to_owned(), daemon.clone()),
            tab_actions: Arc::new(Mutex::new(tab_actions)),
            daemon,
            stub: None,
        }
    }

    /// The stub server, kept for as long as the window.
    pub(super) fn with_stub(self, stub: Option<ob_gui_fixture::Server>) -> Self {
        Self { stub, ..self }
    }

    /// True with no server, or one known to be away.
    pub(super) fn down(&self) -> bool {
        self.daemon.as_ref().is_none_or(Daemon::is_down)
    }
}
