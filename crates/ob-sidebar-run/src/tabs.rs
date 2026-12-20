//! Going to tabs through the multiplexer (`visitTab`, `clickTab`, `travelTab` and `switchTab` of `src/sidebar.ts`).

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use ob_mux::tmux::Mux;
use ob_sidebar::{Entry, TabHost, Travel};
use ob_ws::find_pane;

use crate::history::{History, move_with_history, read_history, travel, visit};

/// The tabs of one sidebar, moved through `mux`.
pub struct MuxTabs<'a> {
    pub mux: &'a dyn Mux,
    pub meta: &'a Path,
    pub own: &'a str,
    /// Runs `overbridge next`, which picks the next tab needing the user and switches to it.
    pub next: &'a dyn Fn(),
}

impl std::fmt::Debug for MuxTabs<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("MuxTabs")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

impl MuxTabs<'_> {
    /// The pane id this tab's sidebar recorded, so a switch lands on it.
    fn sidebar_pane(&self, tab: &str) -> Option<String> {
        let text = fs::read_to_string(self.meta.join("sidebars").join(tab)).ok()?;
        let id = text.trim();

        (!id.is_empty()).then(|| id.to_owned())
    }

    fn switch(&self, tab: &str) -> bool {
        self.mux
            .go_to_tab(tab, self.sidebar_pane(tab).as_deref())
            .ok
    }

    fn moved(&self, before: &History, after: &History, tab: &str) -> bool {
        move_with_history(self.meta, self.mux.session_name(), before, after, || {
            self.switch(tab)
        })
    }

    fn visited(&self, tab: &str) -> bool {
        let before = read_history(self.meta, self.mux.session_name());

        self.moved(&before, &visit(&before, self.own), tab)
    }
}

impl TabHost for MuxTabs<'_> {
    fn visit(&mut self, tab: &str) {
        self.visited(tab);
    }

    fn click(&mut self, tab: &str) {
        if tab == self.own || !self.visited(tab) {
            return;
        }

        if let Some(claude) = find_pane(&self.mux.list_panes(), tab, "claude") {
            self.mux.focus_pane(&claude.id);
        }
    }

    fn travel(&mut self, way: Travel, list: &[Entry]) {
        let before = read_history(self.meta, self.mux.session_name());
        let open: HashSet<String> = list.iter().map(|entry| entry.tab.clone()).collect();
        let moved = travel(&before, way, self.own, &open);

        if let Some(target) = moved.target {
            self.moved(&before, &moved.history, &target);
        }
    }

    fn go_next(&mut self) {
        (self.next)();
    }

    fn is_orchestration(&self, tab: &str) -> bool {
        tab.starts_with('@')
    }
}
