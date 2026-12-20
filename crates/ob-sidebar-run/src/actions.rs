//! The commands the pane's action keys run (`openArtifacts`, `review`, `freeze` and `kill` of `src/sidebar.ts`).

use std::path::Path;

use ob_fs::read_json;
use ob_mux::tmux::{Direction, Mux, NewPane};
use ob_sidebar::{ActionHost, Footer, pending_proposals};
use ob_ws::find_pane;
use serde_json::Value;

use crate::runner::{ChildRunner, Ends};

/// What one sidebar's action keys act on.
#[derive(Clone, Copy)]
pub struct Site<'a> {
    pub mux: &'a dyn Mux,
    pub meta: &'a Path,
    pub own: &'a str,
    /// Where the artifacts viewer opens: the workspace's terminal folder, or the root for an orchestration tab.
    pub cwd: &'a str,
    /// The command that runs `overbridge`, for the viewer's pane.
    pub program: &'a [String],
    /// Begins removing a workspace; the words it was refused with.
    pub remove: &'a dyn Fn(&str) -> Option<String>,
}

impl std::fmt::Debug for Site<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Site")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

/// One sidebar's action keys: overlays open through the mux, commands run as children.
pub struct MuxActions<'a> {
    site: Site<'a>,
    runner: ChildRunner,
    fault: Option<Footer>,
}

impl std::fmt::Debug for MuxActions<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("MuxActions")
            .field("site", &self.site)
            .finish_non_exhaustive()
    }
}

impl<'a> MuxActions<'a> {
    #[must_use]
    pub fn new(site: Site<'a>) -> Self {
        Self {
            runner: ChildRunner::new(site.program.to_vec()),
            site,
            fault: None,
        }
    }

    /// The footer a command that was refused at start, or has since ended, leaves.
    pub fn finished(&mut self) -> Option<Footer> {
        self.fault.take().or_else(|| self.runner.finished())
    }

    fn started(&mut self, what: &str, ends: Ends, args: &[&str]) {
        self.fault = self.runner.start(what, ends, args);
    }

    fn orchestration(&self) -> bool {
        self.site.own.starts_with('@')
    }
}

impl ActionHost for MuxActions<'_> {
    fn open_artifacts(&mut self) -> Option<String> {
        let anchor = self
            .site
            .mux
            .own_pane_id()
            .map(str::to_owned)
            .or_else(|| {
                find_pane(&self.site.mux.list_panes(), self.site.own, "claude")
                    .map(|pane| pane.id.clone())
            })
            .unwrap_or_default();
        let scope: Vec<&str> = if self.orchestration() {
            vec!["--all"]
        } else {
            vec!["--ws", self.site.own]
        };
        let command = self
            .site
            .program
            .iter()
            .map(String::as_str)
            .chain(["artifacts", "viewer"])
            .chain(scope)
            .map(str::to_owned)
            .collect();
        let opened = self.site.mux.new_pane(&NewPane {
            anchor,
            direction: Direction::Right,
            title: format!("{} · artifacts", self.site.own),
            cwd: self.site.cwd.to_owned(),
            command,
            floating: true,
            size: None,
        });

        (!opened).then(|| "could not open the artifacts viewer".to_owned())
    }

    fn proposals_waiting(&mut self) -> bool {
        let file = self
            .site
            .meta
            .join("propose")
            .join(format!("{}.json", self.site.own));
        let batch = read_json::<Value>(&file)
            .ok()
            .flatten()
            .unwrap_or(Value::Null);

        pending_proposals(&batch) > 0
    }

    fn review(&mut self) -> Option<String> {
        if !self.proposals_waiting() {
            return Some(format!("{} has no proposals waiting", self.site.own));
        }

        let own = self.site.own;

        self.started(
            "overbridge propose open",
            Ends::Quietly,
            &["propose", "open", "--ws", own],
        );

        None
    }

    fn freeze(&mut self) {
        let own = self.site.own;

        self.started(
            &format!("overbridge icebox {own}"),
            Ends::Footer,
            &["icebox", own],
        );
    }

    fn kill(&mut self) -> Option<String> {
        (self.site.remove)(self.site.own)
    }
}
