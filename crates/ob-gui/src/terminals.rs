//! The terminal panes of the window: one `ptyd` session per opened workspace, started on first use.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::{AnyElement, App, FocusHandle};
use ob_gui_api::Pane as _;
use ob_terminal::{ClientConfig, PtydClient, SpawnRequest};
use ob_terminal_gpui::{PaneConfig, PaneKind, TerminalPane, session_id};

const COLUMNS: u16 = 80;
const ROWS: u16 = 24;

/// What a workspace's pane is: a live terminal, or why there is none.
enum Slot {
    Live(Box<TerminalPane>),
    Failed(String),
}

/// The root `ptyd` and the workspaces live under: `OVERBRIDGE_ROOT`, else `~/workspaces`.
pub(crate) fn root_from(lookup: impl Fn(&str) -> Option<String>) -> PathBuf {
    lookup("OVERBRIDGE_ROOT")
        .filter(|root| !root.is_empty())
        .map_or_else(
            || PathBuf::from(lookup("HOME").unwrap_or_default()).join("workspaces"),
            PathBuf::from,
        )
}

/// The daemon's socket under `root`.
fn socket(root: &Path) -> PathBuf {
    root.join(".overbridge").join("ptyd.sock")
}

/// The line that opens the agent's session in the real `claude` TUI, from the workspace's `origin.json`; none when the
/// file names no session or an id with anything but letters, digits, `-` and `_`, which a shell must never see.
fn resume_line(origin: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(origin).ok()?;
    let session = value.get("session")?.as_str()?;
    let plain = !session.is_empty()
        && session
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '-' || letter == '_');
    plain.then(|| format!("claude --resume {session}"))
}

/// The program a pane of `kind` runs.
fn argv(kind: PaneKind) -> Vec<String> {
    match kind {
        PaneKind::Claude | PaneKind::Editor => vec!["claude".to_owned()],
        PaneKind::Shell => vec![std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned())],
    }
}

/// The request that starts a pane of `kind` in the workspace folder `cwd`.
fn request(kind: PaneKind, cwd: PathBuf) -> SpawnRequest {
    SpawnRequest {
        argv: argv(kind),
        env: [("TERM".to_owned(), "xterm-256color".to_owned())].into(),
        cwd,
        columns: COLUMNS,
        rows: ROWS,
    }
}

pub(crate) struct Terminals {
    client: PtydClient,
    root: PathBuf,
    slots: BTreeMap<String, Slot>,
}

impl Terminals {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            client: PtydClient::new(socket(&root), ClientConfig::default()),
            root,
            slots: BTreeMap::new(),
        }
    }

    /// Attach to the `workspace` pane of `kind`, starting it when it is not running; the failure stays as the
    /// pane's message, so the window says why instead of staying blank.
    pub(crate) fn ensure(&mut self, workspace: &str, kind: PaneKind, cx: &mut App) {
        let id = session_id(workspace, kind);
        if self.slots.contains_key(&id) {
            return;
        }
        let cwd = self.root.join(workspace);
        let slot = match TerminalPane::open(
            self.client.clone(),
            (&id, kind),
            &request(kind, cwd),
            PaneConfig::default(),
            cx,
        ) {
            Ok(pane) => Slot::Live(Box::new(pane)),
            Err(error) => Slot::Failed(error.to_string()),
        };
        self.slots.insert(id, slot);
    }

    /// Type the resume line for the workspace's agent session into its shell pane, without Enter, so the user sees it
    /// first. Says why when there is no shell pane or no session on record.
    pub(crate) fn resume_in_shell(&self, workspace: &str) -> Result<(), String> {
        let Some(Slot::Live(pane)) = self.slots.get(&session_id(workspace, PaneKind::Shell)) else {
            return Err("no shell pane".to_owned());
        };
        let origin = self
            .root
            .join(".overbridge")
            .join("agent")
            .join(format!("{workspace}.origin.json"));
        let text = std::fs::read_to_string(&origin)
            .map_err(|error| format!("{}: {error}", origin.display()))?;
        let line = resume_line(&text).ok_or_else(|| "no session recorded yet".to_owned())?;
        pane.paste(&line);
        Ok(())
    }

    /// The focus handle of the pane, when it is live.
    pub(crate) fn focus_handle(
        &self,
        workspace: &str,
        kind: PaneKind,
        cx: &App,
    ) -> Option<FocusHandle> {
        match self.slots.get(&session_id(workspace, kind))? {
            Slot::Live(pane) => Some(pane.focus_handle(cx)),
            Slot::Failed(_) => None,
        }
    }

    /// The pane's view, or the reason it has none. The pane returned is the one on screen: every other pane is told it
    /// is hidden, so it stops sending frames to the window.
    pub(crate) fn view(&mut self, workspace: &str, kind: PaneKind) -> Result<AnyElement, String> {
        let shown = session_id(workspace, kind);
        for (id, slot) in &self.slots {
            if let Slot::Live(pane) = slot {
                pane.set_visible(*id == shown);
            }
        }
        match self.slots.get_mut(&shown) {
            Some(Slot::Live(pane)) => Ok(pane.view()),
            Some(Slot::Failed(message)) => Err(message.clone()),
            None => Err("not started".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_resume_line_needs_a_plain_session_id() {
        let cases = [
            (
                r#"{"turn":"t","session":"3f2a-91_b"}"#,
                Some("claude --resume 3f2a-91_b"),
            ),
            (r#"{"turn":"t"}"#, None),
            (r#"{"session":""}"#, None),
            (r#"{"session":"x; rm -rf ~"}"#, None),
            (r#"{"session":7}"#, None),
            ("not json", None),
        ];
        for (origin, expect) in cases {
            assert_eq!(resume_line(origin).as_deref(), expect, "{origin}");
        }
    }

    #[test]
    fn the_root_is_the_variable_else_the_workspaces_folder_of_home() {
        let cases = [
            (vec![("OVERBRIDGE_ROOT", "/r")], "/r"),
            (
                vec![("OVERBRIDGE_ROOT", ""), ("HOME", "/h")],
                "/h/workspaces",
            ),
            (vec![("HOME", "/h")], "/h/workspaces"),
        ];
        for (vars, expect) in cases {
            let lookup = |name: &str| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            };
            assert_eq!(root_from(lookup), PathBuf::from(expect), "{vars:?}");
        }
    }

    #[test]
    fn the_socket_sits_under_the_dot_overbridge_folder() {
        assert_eq!(
            socket(Path::new("/r")),
            PathBuf::from("/r/.overbridge/ptyd.sock")
        );
    }

    #[test]
    fn a_claude_pane_starts_claude_in_the_workspace() {
        let request = request(PaneKind::Claude, PathBuf::from("/r/w"));
        assert_eq!(
            (request.argv, request.cwd, request.columns, request.rows),
            (vec!["claude".to_owned()], PathBuf::from("/r/w"), 80, 24)
        );
    }
}
