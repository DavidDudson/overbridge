//! The panel and terminal panes beside the repo list, found by title and opened or closed through the multiplexer.

use std::path::Path;

use ob_mux::{Direction, Mux, MuxPane, NewPane};

/// The tab, and the folder of the root that holds its checkouts.
pub const EXPLORE_TAB: &str = "@explore";

/// The panel's share of the tab beside the repo list.
const PANEL_SIZE: &str = "75%";

/// What follows the tab name in an explore pane's title, before the repo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Terminal,
    Panel,
}

impl Kind {
    const fn word(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Panel => "panel",
        }
    }

    /// Where the pane sits from the list's own pane, for the error when it cannot open.
    const fn place(self) -> &'static str {
        match self {
            Self::Terminal => "under",
            Self::Panel => "beside",
        }
    }

    /// The `overbridge explore` subcommand the pane runs.
    const fn subcommand(self) -> &'static str {
        match self {
            Self::Terminal => "shell",
            Self::Panel => "panel",
        }
    }

    const fn direction(self) -> Direction {
        match self {
            Self::Terminal => Direction::Down,
            Self::Panel => Direction::Right,
        }
    }

    const fn size(self) -> Option<&'static str> {
        match self {
            Self::Terminal => None,
            Self::Panel => Some(PANEL_SIZE),
        }
    }
}

/// What the panes need to open: the multiplexer, the command that runs `overbridge`, and the root that holds the checkouts.
pub struct Host<'a> {
    pub mux: &'a dyn Mux,
    pub self_command: &'a [String],
    pub root: &'a Path,
}

impl std::fmt::Debug for Host<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Host")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

fn prefix(kind: Kind) -> String {
    format!("{EXPLORE_TAB} · {} · ", kind.word())
}

fn title(kind: Kind, repo: &str) -> String {
    format!("{}{repo}", prefix(kind))
}

fn panes_of(panes: &[MuxPane], kind: Kind) -> Vec<&MuxPane> {
    let start = prefix(kind);

    panes
        .iter()
        .filter(|pane| !pane.exited && pane.tab == EXPLORE_TAB && pane.title.starts_with(&start))
        .collect()
}

/// The repo whose panel is open beside the list, if one is.
pub(crate) fn open_panel_repo(panes: &[MuxPane]) -> Option<String> {
    let start = prefix(Kind::Panel);

    panes_of(panes, Kind::Panel)
        .first()
        .and_then(|pane| pane.title.strip_prefix(&start))
        .map(str::to_owned)
}

/// The repo whose apps to stop when `next` opens: the one open before it, unless that is `next` itself.
pub(crate) fn apps_to_stop(previous: Option<String>, next: &str) -> Option<String> {
    previous.filter(|repo| repo != next)
}

/// Where a repo's checkout is.
#[must_use]
pub fn explore_dir(root: &Path, repo: &str) -> std::path::PathBuf {
    root.join(EXPLORE_TAB).join(repo)
}

/// Open `repo`'s pane of `kind` from this process's own pane; what failed, for the panel.
fn open_pane(repo: &str, kind: Kind, host: &Host<'_>) -> Option<String> {
    let Some(anchor) = host.mux.own_pane_id() else {
        return Some(format!(
            "could not find this pane to open the {} {}",
            kind.word(),
            kind.place()
        ));
    };
    let command = host
        .self_command
        .iter()
        .cloned()
        .chain([
            "explore".to_owned(),
            kind.subcommand().to_owned(),
            repo.to_owned(),
        ])
        .collect();
    let pane = NewPane {
        anchor: anchor.to_owned(),
        direction: kind.direction(),
        title: title(kind, repo),
        cwd: explore_dir(host.root, repo).to_string_lossy().into_owned(),
        command,
        floating: false,
        size: kind.size().map(str::to_owned),
    };

    (!host.mux.new_pane(&pane)).then(|| format!("could not open the {}", kind.word()))
}

fn close_all(host: &Host<'_>, ids: &[&MuxPane]) {
    for pane in ids {
        host.mux.close_pane(&pane.id);
    }
}

/// Leave one panel open beside the list, on `repo`: another repo's panel and terminal are closed, a missing panel opened. A missing panel takes
/// the terminals with it, so the new one opens its own below itself, not beside a stray one.
pub(crate) fn show_panel(repo: &str, host: &Host<'_>) -> Option<String> {
    let panes = host.mux.list_panes();
    let side_panels = panes_of(&panes, Kind::Panel);
    let panel_name = title(Kind::Panel, repo);
    let shell_name = title(Kind::Terminal, repo);
    let is_open = side_panels.iter().any(|pane| pane.title == panel_name);
    let stale: Vec<&MuxPane> = side_panels
        .iter()
        .copied()
        .filter(|pane| pane.title != panel_name)
        .chain(
            panes_of(&panes, Kind::Terminal)
                .into_iter()
                .filter(|pane| !is_open || pane.title != shell_name),
        )
        .collect();

    close_all(host, &stale);

    if is_open {
        None
    } else {
        open_pane(repo, Kind::Panel, host)
    }
}

/// Leave one terminal open under the panel, on `repo`: another repo's is closed, a missing one opened; what failed, for the panel.
#[must_use]
pub fn show_terminal(repo: &str, host: &Host<'_>) -> Option<String> {
    let panes = host.mux.list_panes();
    let mine = title(Kind::Terminal, repo);
    let open = panes_of(&panes, Kind::Terminal);
    let stale: Vec<&MuxPane> = open
        .iter()
        .copied()
        .filter(|pane| pane.title != mine)
        .collect();

    close_all(host, &stale);

    if open.iter().any(|pane| pane.title == mine) {
        None
    } else {
        open_pane(repo, Kind::Terminal, host)
    }
}

/// The terminal button: close `repo`'s terminal when open, else open it; what failed, for the panel.
#[must_use]
pub fn toggle_terminal(repo: &str, host: &Host<'_>) -> Option<String> {
    let panes = host.mux.list_panes();
    let mine = title(Kind::Terminal, repo);
    let open: Vec<&MuxPane> = panes_of(&panes, Kind::Terminal)
        .into_iter()
        .filter(|pane| pane.title == mine)
        .collect();

    if open.is_empty() {
        return open_pane(repo, Kind::Terminal, host);
    }

    close_all(host, &open);

    None
}

/// Close every panel and terminal, so the list does not leave them behind when it quits.
pub(crate) fn close_explore_panes(host: &Host<'_>) {
    let panes = host.mux.list_panes();
    let all: Vec<&MuxPane> = panes_of(&panes, Kind::Panel)
        .into_iter()
        .chain(panes_of(&panes, Kind::Terminal))
        .collect();

    close_all(host, &all);
}

#[cfg(test)]
mod tests;
