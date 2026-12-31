//! The terminals and editors behind the workspace panes, and the starts of their agents. It reads
//! no other state: the facts come in as arguments.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use gpui::{App, FocusHandle};
use ob_terminal_gpui::{PaneKind, session_id};

use super::agent_start::AgentStarts;
use crate::terminals::Terminals;

/// What a finished replacement check leaves to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Revival {
    Replaced,
    /// A change came in while the check ran.
    Again,
    Done,
}

pub(super) struct PanesHost {
    pub(super) terminals: Terminals,
    pub(super) starts: AgentStarts,
    /// The workspace whose terminal the last frame attached.
    attached: Option<String>,
    /// The focus of an agent pane just replaced, which the next frame hands on.
    replaced: Option<FocusHandle>,
    /// Some while a replacement check runs, true when another is owed.
    reviving: Option<bool>,
    /// The workspaces whose pane shows the shell.
    shells: HashSet<String>,
    /// Each until its editor exits, the newest last.
    editors: HashMap<String, Vec<String>>,
}

impl PanesHost {
    pub(super) fn new(terminals: Terminals) -> Self {
        Self {
            terminals,
            starts: AgentStarts::default(),
            attached: None,
            replaced: None,
            reviving: None,
            shells: HashSet::new(),
            editors: HashMap::new(),
        }
    }

    /// The pane of `ws`, where `beside` says a side of its own shows the shell.
    pub(super) fn kind_of(&self, ws: &str, beside: bool) -> PaneKind {
        if self.shells.contains(ws) && !beside {
            PaneKind::Shell
        } else {
            PaneKind::Claude
        }
    }

    #[cfg(test)]
    pub(super) fn shows_shell(&self, ws: &str) -> bool {
        self.shells.contains(ws)
    }

    pub(super) fn show_shell(&mut self, ws: String) {
        self.shells.insert(ws);
    }

    pub(super) fn toggle_shell(&mut self, ws: String) {
        if !self.shells.remove(&ws) {
            self.shells.insert(ws);
        }
    }

    pub(super) fn top_editor(&self, ws: &str) -> Option<&String> {
        self.editors.get(ws).and_then(|stack| stack.last())
    }

    /// Why the editor did not start, if it did not.
    pub(super) fn open_editor(
        &mut self,
        ws: &str,
        target: (&Path, Option<u32>),
        cx: &mut App,
    ) -> Result<(), String> {
        let id = self.terminals.open_editor(ws, target, cx);
        if let Some(message) = self.terminals.take_failure(&id) {
            return Err(message);
        }
        let stack = self.editors.entry(ws.to_owned()).or_default();
        if !stack.contains(&id) {
            stack.push(id);
        }

        Ok(())
    }

    /// True when the top editor of `ws` had exited and is now closed.
    pub(super) fn close_finished_editor(&mut self, ws: &str) -> bool {
        let Some(id) = self.top_editor(ws).filter(|id| self.terminals.is_over(id)) else {
            return false;
        };
        let id = id.clone();
        self.terminals.close(&id);
        if let Some(stack) = self.editors.get_mut(ws) {
            stack.pop();
        }

        true
    }

    /// Attaches the terminals on screen. A move retries a failed attach; a frame on the same
    /// workspace does not.
    pub(super) fn attach(&mut self, ws: String, kinds: Vec<PaneKind>, cx: &mut App) {
        if kinds.is_empty() {
            return;
        }
        let moved = self.attached.as_ref() != Some(&ws);
        for kind in kinds {
            if moved || !self.terminals.has(&session_id(&ws, kind)) {
                self.terminals.ensure(&ws, kind, cx);
            }
        }
        self.attached = Some(ws);
    }

    /// The check to run off the window thread, naming the workspace shown. One is in flight, and a
    /// call during it asks for one more.
    pub(super) fn revive(
        &mut self,
        shown: Option<&str>,
    ) -> Option<(String, impl FnOnce() -> bool + Send + use<>)> {
        if let Some(again) = &mut self.reviving {
            *again = true;
            return None;
        }
        let ws = shown?;
        let check = self.terminals.replacement_check(ws)?;
        self.reviving = Some(false);

        Some((ws.to_owned(), check))
    }

    pub(super) fn finish_revive(&mut self, ws: &str, running: bool, cx: &mut App) -> Revival {
        let again = self.reviving.take() == Some(true);
        if !running {
            return if again { Revival::Again } else { Revival::Done };
        }
        let focus = self
            .terminals
            .focus_handle(&session_id(ws, PaneKind::Claude), cx);
        if !self.terminals.replace_agent(ws, cx) {
            return Revival::Done;
        }
        self.replaced = focus;

        Revival::Replaced
    }

    pub(super) const fn take_replaced(&mut self) -> Option<FocusHandle> {
        self.replaced.take()
    }

    /// Ends the editors with the host they ran on.
    pub(super) fn use_host(&mut self, sock: &Path) {
        self.terminals.use_host(sock);
        self.editors.clear();
    }

    pub(super) fn retain(&mut self, listed: impl Fn(&str) -> bool) {
        self.terminals.retain(&listed);
        self.shells.retain(|ws| listed(ws));
        self.editors.retain(|ws, _| listed(ws));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui::TestAppContext;
    use ob_gui_api::Theme;
    use pretty_assertions::assert_eq;

    use super::*;

    fn host() -> PanesHost {
        PanesHost::new(Terminals::new(
            PathBuf::from("/dev/null/obg"),
            Theme::darcula(),
        ))
    }

    #[test]
    fn a_toggled_shell_takes_the_pane_unless_it_has_a_side() {
        let mut host = host();
        host.toggle_shell("ws1".to_owned());
        let cases = [
            (("ws1", false), PaneKind::Shell),
            (("ws1", true), PaneKind::Claude),
            (("ws2", false), PaneKind::Claude),
        ];

        for ((ws, beside), want) in cases {
            assert_eq!(host.kind_of(ws, beside), want, "{ws} {beside}");
        }
        host.toggle_shell("ws1".to_owned());
        assert_eq!(host.kind_of("ws1", false), PaneKind::Claude);
    }

    #[gpui::test]
    fn a_change_during_a_check_asks_for_one_more(cx: &mut TestAppContext) {
        let mut host = host();
        host.reviving = Some(false);

        assert!(host.revive(Some("ws1")).is_none());
        let after = cx.update(|cx| host.finish_revive("ws1", false, cx));

        assert_eq!(after, Revival::Again);
    }
}
