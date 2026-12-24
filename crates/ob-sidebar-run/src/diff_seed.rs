//! Opens the diff column of the pane's own tab once the tab is in view. It seeds layout only: obd keeps the agent pane and the tabs.

use ob_mux::tmux::{Direction, Mux, MuxPane, NewPane};
use ob_ws::{find_pane, pane_title};

/// `Retry` while the tab's panes are not listed yet.
#[derive(Debug, PartialEq, Eq)]
enum DiffSeed {
    Done,
    Retry,
    Beside(String),
}

/// A failed multiplexer query lists no panes, so only a listed sidebar proves the tab exists. A tab with a diff pane, or whose Claude exited, is done.
fn plan(panes: &[MuxPane], ws: &str) -> DiffSeed {
    if !panes
        .iter()
        .any(|pane| pane.tab == ws && pane.title == "sidebar")
    {
        return DiffSeed::Retry;
    }

    if find_pane(panes, ws, "diff").is_some() {
        return DiffSeed::Done;
    }

    if let Some(claude) = find_pane(panes, ws, "claude") {
        return DiffSeed::Beside(claude.id.clone());
    }
    let title = pane_title(ws, "claude");

    if panes
        .iter()
        .any(|pane| pane.exited && pane.tab == ws && pane.title == title)
    {
        DiffSeed::Done
    } else {
        DiffSeed::Retry
    }
}

/// Orchestration tabs have no diff column.
pub struct DiffSeeder<'a> {
    mux: &'a dyn Mux,
    own: String,
    program: Vec<String>,
    cwd: String,
    done: bool,
}

impl std::fmt::Debug for DiffSeeder<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("DiffSeeder")
            .field("own", &self.own)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl<'a> DiffSeeder<'a> {
    /// `program` runs `overbridge`; `cwd` is the tab's folder.
    #[must_use]
    pub fn new(mux: &'a dyn Mux, own: &str, program: &[String], cwd: &str) -> Self {
        Self {
            mux,
            own: own.to_owned(),
            program: program.to_vec(),
            cwd: cwd.to_owned(),
            done: own.starts_with('@'),
        }
    }

    /// When `focused` is this tab and it has no diff, opens one beside Claude and refocuses Claude. A refused open counts as done.
    pub fn seed(&mut self, focused: Option<&str>) {
        if self.done || focused != Some(self.own.as_str()) {
            return;
        }

        match plan(&self.mux.list_panes(), &self.own) {
            DiffSeed::Retry => {}
            DiffSeed::Done => self.done = true,
            DiffSeed::Beside(claude) => {
                self.done = true;
                self.open_beside(&claude);
            }
        }
    }

    fn open_beside(&self, claude: &str) {
        let opened = self.mux.new_pane(&NewPane {
            anchor: claude.to_owned(),
            direction: Direction::Right,
            title: pane_title(&self.own, "diff"),
            cwd: self.cwd.clone(),
            command: self
                .program
                .iter()
                .cloned()
                .chain(["diff", "pane", "--ws", self.own.as_str()].map(str::to_owned))
                .collect(),
            floating: false,
            size: None,
        });

        // opening focuses the new pane; the agent keeps the keyboard
        // a pane that cannot take focus back leaves the diff focused, which the next click undoes
        let _refocused = opened && self.mux.focus_pane(claude);
    }
}
