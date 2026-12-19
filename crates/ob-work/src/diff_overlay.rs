//! The diff viewer as an overlay on the workspace's tab, as `showDiffViewer` and `openDiffOverlay` of `src/panes.ts` open it.

use std::path::{Path, PathBuf};

use ob_cli::Env;

use crate::diff_ws::Failure;
use ob_mux::tmux::{Direction, NewPane};
use ob_mux::{Mux as _, MuxPane, exec, tmux};
use serde_json::Value;

/// Opens the viewer over a tab; the error is what TypeScript says after `overbridge: `.
pub(crate) trait Overlay {
    /// Open the viewer unless one follows `diff-focus` already (an open one, or the turn scope).
    fn show(&self, env: &Env, ws: &str) -> Result<(), Failure>;
    /// Open the viewer as an overlay whatever is open.
    fn open(&self, env: &Env, ws: &str) -> Result<(), Failure>;
}

/// The title of the viewer's pane.
fn title(ws: &str) -> String {
    format!("{ws} \u{b7} diff (viewer)")
}

/// The pane the overlay opens over: this one, else the tab's Claude pane.
fn anchor(own: Option<&str>, panes: &[MuxPane], ws: &str) -> String {
    own.map(str::to_owned)
        .or_else(|| {
            panes
                .iter()
                .find(|pane| {
                    !pane.exited && pane.tab == ws && pane.title == format!("{ws} \u{b7} claude")
                })
                .map(|pane| pane.id.clone())
        })
        .unwrap_or_default()
}

/// Whether the saved view of `ws` is the turn scope, which a viewer already open follows by itself.
fn turn_scope(meta: &Path, ws: &str) -> bool {
    std::fs::read_to_string(meta.join("diff-view").join(format!("{ws}.json")))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .is_some_and(|view| view.get("scope").and_then(Value::as_str) == Some("turn"))
}

/// Where a terminal opens: the first claimed repo's worktree, else the workspace folder.
fn terminal_dir(env: &Env, ws: &str) -> PathBuf {
    let first = std::fs::read_to_string(env.meta().join("state.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|state| {
            state
                .get("workspaces")?
                .get(ws)?
                .get("repos")?
                .as_object()?
                .keys()
                .next()
                .cloned()
        });

    first.map_or_else(|| env.root.join(ws), |repo| env.root.join(ws).join(repo))
}

/// The program that runs overbridge in the panes: `OVERBRIDGE_SELF` split on spaces, else this executable.
pub(crate) fn own_command() -> Vec<String> {
    std::env::var("OVERBRIDGE_SELF")
        .ok()
        .filter(|own| !own.is_empty())
        .map_or_else(
            || {
                std::env::current_exe()
                    .ok()
                    .and_then(|path| path.to_str().map(str::to_owned))
                    .into_iter()
                    .collect()
            },
            |own| own.split(' ').map(str::to_owned).collect(),
        )
}

/// tmux, through `ob-mux`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tmux;

/// The tmux client of this session; None outside tmux.
pub(crate) fn client() -> Option<tmux::Client<exec::System>> {
    let var = |name: &str| std::env::var(name).ok();

    var("TMUX")?;

    Some(tmux::Client::new(
        exec::System::default(),
        tmux::Options {
            session: var("OVERBRIDGE_SESSION").unwrap_or_else(|| "workspaces".to_owned()),
            in_session: true,
            own_pane: var("TMUX_PANE"),
            conf: None,
        },
    ))
}

impl Overlay for Tmux {
    fn show(&self, env: &Env, ws: &str) -> Result<(), Failure> {
        let open = client().is_some_and(|client| {
            client
                .list_panes()
                .iter()
                .any(|pane| !pane.exited && pane.tab == ws && pane.title == title(ws))
        });

        if open || turn_scope(&env.meta(), ws) {
            return Ok(());
        }

        self.open(env, ws)
    }

    fn open(&self, env: &Env, ws: &str) -> Result<(), Failure> {
        let mut command = own_command();

        command.extend(["diff", "viewer", "--ws", ws].map(str::to_owned));

        let opened = client().is_some_and(|client| {
            client.new_pane(&NewPane {
                anchor: anchor(client.own_pane_id(), &client.list_panes(), ws),
                direction: Direction::Right,
                title: title(ws),
                cwd: terminal_dir(env, ws).to_string_lossy().into_owned(),
                command,
                floating: true,
                size: None,
            })
        });

        if opened {
            Ok(())
        } else {
            Err("could not open the diff viewer".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn pane(id: &str, tab: &str, title: &str, exited: bool) -> MuxPane {
        MuxPane {
            id: id.to_owned(),
            tab: tab.to_owned(),
            title: title.to_owned(),
            exited,
        }
    }

    #[test]
    fn the_overlay_opens_over_this_pane_else_the_live_claude_pane() {
        let panes = [
            pane("%1", "w", "w \u{b7} claude", true),
            pane("%2", "w", "w \u{b7} claude", false),
            pane("%3", "v", "v \u{b7} claude", false),
        ];

        assert_eq!(
            (
                anchor(Some("%9"), &panes, "w"),
                anchor(None, &panes, "w"),
                anchor(None, &[], "w")
            ),
            ("%9".to_owned(), "%2".to_owned(), String::new())
        );
    }

    #[test]
    fn a_terminal_opens_in_the_first_repo_else_the_workspace_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
        };

        std::fs::create_dir_all(env.meta()).expect("meta");
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"version":1,"workspaces":{"w":{"repos":{"app":{},"lib":{}}},"e":{"repos":{}}}}"#,
        )
        .expect("state");

        assert_eq!(
            (terminal_dir(&env, "w"), terminal_dir(&env, "e")),
            (dir.path().join("w/app"), dir.path().join("e"))
        );
    }
}
