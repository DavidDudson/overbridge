//! The orchestration tabs the window shows over a workspace's pane, each over one view of the server.
//!
//! No window type here. A tab is a [`Tab`]; opening one reads its view off the window's thread with a [`Reader`], and the read
//! comes back to [`Tabs::apply`], which keeps the model for [`Tabs::lines`]. The requests tab has its own host
//! (`requests_host.rs`) because a decision is posted from it.

use ob_gui_api::{Command, Key, KeyOutcome, Pane as _, Target};
use ob_gui_views::{
    Fetch as _, FetchError, PrKind, PrsPane, ReviewPane, StatsPane, ViewKey, ViewLine, WorklistPane,
};

use crate::daemon::Daemon;
use crate::top_host::Prefetched;

/// One orchestration tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    /// `@work`: the tickets.
    Work,
    /// `@prs`: your pull requests and the ones asked of you.
    Prs,
    /// `@requests`: what waits on the user's decision.
    Requests,
    /// `@local-review`: the workspaces ready for review.
    Review,
    /// `@perf`: the review statistics.
    Perf,
}

impl Tab {
    pub(crate) const ALL: [Self; 5] = [
        Self::Work,
        Self::Prs,
        Self::Requests,
        Self::Review,
        Self::Perf,
    ];

    /// The name the tmux tab goes by.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Work => "@work",
            Self::Prs => "@prs",
            Self::Requests => "@requests",
            Self::Review => "@local-review",
            Self::Perf => "@perf",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Work => "Tickets",
            Self::Prs => "Pull Requests",
            Self::Requests => "Requests",
            Self::Review => "Local review",
            Self::Perf => "Stats",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.name() == name)
    }

    /// The views the tab shows.
    pub(crate) fn views(self) -> Vec<ViewKey> {
        match self {
            Self::Work => vec![ViewKey::Worklist],
            Self::Prs => vec![ViewKey::Prs(PrKind::Prs), ViewKey::Prs(PrKind::Reviews)],
            Self::Requests => vec![ViewKey::Requests],
            Self::Review => vec![ViewKey::Review],
            Self::Perf => vec![ViewKey::Stats],
        }
    }
}

/// One palette command per tab, which opens it.
pub(crate) fn commands() -> Vec<Command> {
    Tab::ALL
        .into_iter()
        .map(|tab| Command {
            title: format!("Tab: {} {}", tab.name(), tab.label()),
            target: Target::Tab(tab.name().to_owned()),
        })
        .collect()
}

/// A read of a tab's view, blocking, so it runs on a background thread.
pub(crate) struct Reader {
    key: ViewKey,
    daemon: Option<Daemon>,
}

impl Reader {
    pub(crate) const fn new(key: ViewKey, daemon: Option<Daemon>) -> Self {
        Self { key, daemon }
    }

    pub(crate) fn run(self) -> (ViewKey, Result<String, FetchError>) {
        let body = self.daemon.as_ref().map_or_else(
            || Err(FetchError::Unavailable("no obd socket".to_owned())),
            |daemon| daemon.get(&self.key.path()),
        );

        (self.key, body)
    }
}

/// The panes of the tabs that only read.
#[derive(Default)]
pub(crate) struct Tabs {
    work: WorklistPane,
    prs: PrsPane,
    review: ReviewPane,
    stats: StatsPane,
}

impl Tabs {
    /// Takes in a read of `key`. Returns whether to redraw.
    pub(crate) fn apply(&mut self, key: &ViewKey, body: Result<String, FetchError>) -> bool {
        let fetch = Prefetched {
            path: key.path(),
            body,
        };

        match key {
            ViewKey::Stats => self.stats.refresh(&fetch),
            ViewKey::Worklist => self.work.refresh(&fetch),
            ViewKey::Prs(kind) => self.prs.refresh(&fetch, *kind),
            ViewKey::Review => self.review.refresh(&fetch),
            ViewKey::Sidebar
            | ViewKey::Agent(_)
            | ViewKey::Top(_)
            | ViewKey::Turns(_)
            | ViewKey::Requests
            | ViewKey::Proposals
            | ViewKey::Diff(_) => false,
        }
    }

    /// Gives `key` to the pane of `tab`.
    pub(crate) fn key(&mut self, tab: Tab, key: &Key) -> KeyOutcome {
        match tab {
            Tab::Work => self.work.key(key),
            Tab::Prs => self.prs.key(key),
            Tab::Review => self.review.key(key),
            Tab::Perf => self.stats.key(key),
            Tab::Requests => KeyOutcome::Ignored,
        }
    }

    /// What to draw for `tab`.
    pub(crate) fn lines(&mut self, tab: Tab) -> Vec<ViewLine> {
        match tab {
            Tab::Work => self.work.view(),
            Tab::Prs => self.prs.view(),
            Tab::Review => self.review.view(),
            Tab::Perf => self.stats.view(),
            Tab::Requests => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;

    use super::*;

    const STATS: &str = include_str!("../../../proto/fixtures/gui/gui-stats.full.json");

    #[test]
    fn each_tab_is_a_palette_command_that_names_it() {
        let titles: Vec<_> = commands()
            .into_iter()
            .map(|command| command.title)
            .collect();

        assert_eq!(
            titles,
            [
                "Tab: @work Tickets",
                "Tab: @prs Pull Requests",
                "Tab: @requests Requests",
                "Tab: @local-review Local review",
                "Tab: @perf Stats",
            ]
        );
        assert_eq!(
            commands().first().map(|command| command.target.clone()),
            Some(Target::Tab("@work".to_owned()))
        );
        assert_eq!(Tab::from_name("@perf"), Some(Tab::Perf));
        assert_eq!(Tab::from_name("@nope"), None);
    }

    #[test]
    fn a_read_fills_the_pane_of_the_tab_that_shows_that_view() {
        let mut tabs = Tabs::default();
        let reads = [
            (
                ViewKey::Worklist,
                include_str!("../../../proto/fixtures/gui/gui-worklist.full.json"),
                Tab::Work,
            ),
            (
                ViewKey::Prs(PrKind::Prs),
                include_str!("../../../proto/fixtures/gui/gui-prs.full.json"),
                Tab::Prs,
            ),
            (
                ViewKey::Review,
                include_str!("../../../proto/fixtures/gui/gui-review.full.json"),
                Tab::Review,
            ),
        ];

        for (key, body, tab) in reads {
            assert!(tabs.apply(&key, Ok(body.to_owned())), "{key:?}");
            assert!(tabs.lines(tab).len() > 1 || tab == Tab::Review, "{tab:?}");
        }
        assert_eq!(tabs.apply(&ViewKey::Requests, Ok("{}".to_owned())), false);
    }

    #[test]
    fn a_stats_read_fills_the_perf_tab_and_a_read_of_another_view_does_not() {
        let mut tabs = Tabs::default();
        assert_eq!(tabs.lines(Tab::Perf).len(), 1);

        assert!(tabs.apply(&ViewKey::Stats, Ok(STATS.to_owned())));
        assert_eq!(tabs.apply(&ViewKey::Stats, Ok(STATS.to_owned())), false);
        assert!(tabs.lines(Tab::Perf).len() > 2);
    }

    #[test]
    fn keys_the_perf_tab_does_not_know_pass_through() {
        let mut tabs = Tabs::default();
        let key = |name: &str| Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        };

        assert_eq!(tabs.key(Tab::Perf, &key("q")), KeyOutcome::Ignored);
        assert_eq!(tabs.key(Tab::Perf, &key("tab")), KeyOutcome::Consumed);
    }
}
