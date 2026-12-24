//! The apps of every checkout: which show, under which name and in what order.

use ob_proto::gui::{AppProblem, AppRow, Apps, RunStatus};
use serde::Deserialize;

/// The workspace key of the Explore checkouts.
const EXPLORE: &str = "@explore";
/// What the Explore checkouts are shown as: they sit on the default branch.
const EXPLORE_OWNER: &str = "main";

/// One app as the reader found it.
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
}

/// One checkout: its declared apps, or why they cannot be read.
#[derive(Debug, Clone, Deserialize)]
pub struct CheckoutIn {
    pub workspace: String,
    pub repo: String,
    /// An admin, iceboxed or review workspace: only an app with a record shows.
    #[serde(default, rename = "setAside")]
    pub set_aside: bool,
    /// The checkout holds an app record.
    #[serde(default)]
    pub recorded: bool,
    #[serde(default)]
    pub apps: Vec<AppIn>,
    #[serde(default)]
    pub error: Option<String>,
}

/// The checkouts, in the order they are listed.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub checkouts: Vec<CheckoutIn>,
}

fn owner_of(workspace: &str) -> String {
    if workspace == EXPLORE {
        EXPLORE_OWNER.to_owned()
    } else {
        workspace.to_owned()
    }
}

/// The `apps` model of `input`.
#[must_use]
pub fn apps(input: Input) -> Apps {
    let mut rows = Vec::new();
    let mut problems = Vec::new();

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
                }),
        );
    }

    Apps { rows, problems }
}
