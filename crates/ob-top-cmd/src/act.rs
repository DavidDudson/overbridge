//! What a press does, as a value the host carries out, and the two-press Cleanup rule.

use crate::buttons::{Action, Button, Pane, button_url};
use crate::model::{AppStatus, PrTarget, Snapshot};

/// What a host does for a pressed button. Starting, stopping and the configured commands go through the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Open(String),
    /// Launch the command detached.
    Spawn(Vec<String>),
    /// Start the app at this index of the snapshot.
    Start(usize),
    Stop(usize),
    Pane(Pane),
    Cleanup,
    /// Turn the PR (or its stack) ready for review (`ready`), or back to draft.
    Ready {
        pr: PrTarget,
        ready: bool,
    },
    Merge(PrTarget),
    /// Run the configured button at this index of the snapshot.
    Run(usize),
    Back,
}

/// What pressing `button` does, or nothing for a configured button with neither a URL nor a command.
#[must_use]
pub fn activate(button: &Button, snap: &Snapshot) -> Option<Act> {
    match &button.action {
        Action::Link(url) => Some(Act::Open(url.clone())),
        Action::Editor { cmd, dir } => {
            let mut command = cmd.clone();
            command.push(dir.clone());

            Some(Act::Spawn(command))
        }
        Action::Pane(pane) => Some(Act::Pane(*pane)),
        Action::Cleanup => Some(Act::Cleanup),
        Action::Back => Some(Act::Back),
        Action::Ready(pr) => Some(Act::Ready {
            pr: pr.clone(),
            ready: pr.draft,
        }),
        Action::Merge(pr) => Some(Act::Merge(pr.clone())),
        Action::Custom(at) => {
            let custom = snap.custom.get(*at)?;

            custom
                .url
                .as_deref()
                .filter(|url| !url.is_empty())
                .map_or_else(
                    || custom.run.then_some(Act::Run(*at)),
                    |url| Some(Act::Open(button_url(url, &custom.env))),
                )
        }
        Action::App(at) => {
            let live = snap
                .apps
                .get(*at)
                .is_some_and(|app| matches!(app.status, AppStatus::Running | AppStatus::Starting));

            Some(if live {
                Act::Stop(*at)
            } else {
                Act::Start(*at)
            })
        }
    }
}

/// `o` on an app button: its URL when it is running.
#[must_use]
pub fn open_target(button: &Button, snap: &Snapshot) -> Option<String> {
    let Action::App(at) = &button.action else {
        return None;
    };
    let app = snap.apps.get(*at)?;

    (app.status == AppStatus::Running)
        .then(|| app.url.clone())
        .flatten()
}

/// Presses of Cleanup within this long of the first one confirm it.
pub const CLEANUP_ARM_MS: u64 = 5_000;

/// The state after a Cleanup press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupPress {
    pub confirmed: bool,
    pub armed_at: Option<u64>,
}

/// The first press arms Cleanup; a second within `CLEANUP_ARM_MS` confirms.
#[must_use]
pub const fn press_cleanup(armed_at: Option<u64>, now: u64) -> CleanupPress {
    match armed_at {
        Some(first) if now.saturating_sub(first) <= CLEANUP_ARM_MS => CleanupPress {
            confirmed: true,
            armed_at: None,
        },
        Some(_) | None => CleanupPress {
            confirmed: false,
            armed_at: Some(now),
        },
    }
}
