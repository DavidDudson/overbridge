//! Which apps show, under which name and in what order.

use ob_proto::gui::{
    AppBrowser, AppProblem, AppRow, AppStarter, Apps, CheckoutBrowser, LeftOver, RunStatus,
};
use serde::Deserialize;

/// Workspace key of the Explore checkouts.
const EXPLORE: &str = "@explore";
/// Explore checkouts sit on the default branch.
const EXPLORE_OWNER: &str = "main";

#[derive(Debug, Clone, Deserialize)]
pub struct AppIn {
    pub id: String,
    pub label: String,
    pub status: RunStatus,
    pub available: bool,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub url: Option<String>,
    pub dir: String,
    pub log: String,
    #[serde(default, rename = "leftOver")]
    pub left_over: Option<LeftOver>,
    #[serde(default, rename = "startedBy")]
    pub started_by: Option<AppStarter>,
    #[serde(default, rename = "startedAtMs")]
    pub started_at_ms: Option<u64>,
    #[serde(default, rename = "preferredPort")]
    pub preferred_port: Option<u16>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CheckoutIn {
    pub workspace: String,
    pub repo: String,
    /// Admin, iceboxed or review: only apps with a record show.
    #[serde(default, rename = "setAside")]
    pub set_aside: bool,
    /// Has an app record.
    #[serde(default)]
    pub recorded: bool,
    #[serde(default)]
    pub apps: Vec<AppIn>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub browser: Option<AppBrowser>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub checkouts: Vec<CheckoutIn>,
    /// The root's `guard.browser-mcp`.
    #[serde(default)]
    pub browser_drive: bool,
}

fn owner_of(workspace: &str) -> String {
    if workspace == EXPLORE {
        EXPLORE_OWNER.to_owned()
    } else {
        workspace.to_owned()
    }
}

#[must_use]
pub fn apps(input: Input) -> Apps {
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    let browsers = input
        .checkouts
        .iter()
        .filter_map(|at| {
            Some(CheckoutBrowser {
                workspace: at.workspace.clone(),
                repo: at.repo.clone(),
                browser: at.browser?,
            })
        })
        .collect();

    for at in input.checkouts {
        let owner = owner_of(&at.workspace);

        if let Some(reason) = at.error {
            if !at.set_aside || at.recorded {
                problems.push(AppProblem {
                    owner,
                    workspace: at.workspace,
                    repo: at.repo,
                    reason,
                });
            }

            continue;
        }

        rows.extend(
            at.apps
                .into_iter()
                .filter(|app| !at.set_aside || app.status != RunStatus::Stopped)
                .map(|app| AppRow {
                    owner: owner.clone(),
                    workspace: at.workspace.clone(),
                    repo: at.repo.clone(),
                    id: app.id,
                    label: app.label,
                    status: app.status,
                    available: app.available,
                    port: app.port,
                    url: app.url,
                    dir: app.dir,
                    log: app.log,
                    left_over: app.left_over,
                    started_by: app.started_by,
                    started_at_ms: app.started_at_ms,
                    preferred_port: app.preferred_port,
                }),
        );
    }

    Apps {
        rows,
        problems,
        browsers,
        browser_drive: input.browser_drive,
    }
}
