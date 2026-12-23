//! Bringing Claude back into a tab whose pane was closed or left behind exited (`ensureAgentPane` in `src/agent-keep.ts`).
//! `plan_reopen` decides from the listed panes; `ensure_agent_pane` carries it out.

use ob_mux::tmux::{Direction, Mux, MuxPane, NewPane};

use crate::LaunchRole;

/// After opening a Claude pane, leave the multiplexer this long to list it before another is opened.
pub const REOPEN_COOLDOWN_MS: u64 = 10_000;

/// Whether a replacement Claude given a prompt starts a new conversation or continues the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conversation {
    Fresh,
    Continue,
}

/// The title of `ws`'s pane of `kind` (`claude`, `diff`, `terminal`, `top`).
#[must_use]
pub fn pane_title(ws: &str, kind: &str) -> String {
    format!("{ws} · {kind}")
}

/// The live pane of `kind` in `ws`'s tab, if any.
#[must_use]
pub fn find_pane<'panes>(
    panes: &'panes [MuxPane],
    ws: &str,
    kind: &str,
) -> Option<&'panes MuxPane> {
    let title = pane_title(ws, kind);

    panes
        .iter()
        .find(|pane| !pane.exited && pane.tab == ws && pane.title == title)
}

/// What to do to bring Claude back: the exited Claude panes to clear, then where to open it (none: nowhere to put it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub close: Vec<String>,
    pub open: Option<(String, Direction)>,
}

/// Where a replacement Claude opens: left of the diff (or terminal) pane, which hold the right-hand column, else under the top panel.
#[must_use]
pub fn placement(panes: &[MuxPane], ws: &str) -> Option<(String, Direction)> {
    find_pane(panes, ws, "diff")
        .or_else(|| find_pane(panes, ws, "terminal"))
        .map(|beside| (beside.id.clone(), Direction::Left))
        .or_else(|| find_pane(panes, ws, "top").map(|top| (top.id.clone(), Direction::Down)))
}

/// Decide whether to reopen Claude in `ws`.
///
/// None unless the tab's sidebar pane is listed (a failed multiplexer query lists no panes, so it never opens any), Claude is
/// not running and the last open is older than the cooldown.
#[must_use]
pub fn plan_reopen(
    panes: &[MuxPane],
    ws: &str,
    now_ms: u64,
    last_opened_ms: Option<u64>,
) -> Option<Plan> {
    let sidebar = panes
        .iter()
        .any(|pane| pane.tab == ws && pane.title == "sidebar");

    if !sidebar
        || find_pane(panes, ws, "claude").is_some()
        || last_opened_ms.is_some_and(|last| now_ms.saturating_sub(last) < REOPEN_COOLDOWN_MS)
    {
        return None;
    }
    let title = pane_title(ws, "claude");
    // a command pane that exited stays behind in tmux; clear it so the tab does not collect corpses
    let close = panes
        .iter()
        .filter(|pane| pane.exited && pane.tab == ws && pane.title == title)
        .map(|pane| pane.id.clone())
        .collect();

    Some(Plan {
        close,
        open: placement(panes, ws),
    })
}

/// The command Claude's pane runs: `overbridge claude <ws> -- ...`. With a prompt it starts on it (continuing the last
/// conversation when asked), else it continues.
#[must_use]
pub fn agent_command(
    own: &[String],
    ws: &str,
    role: LaunchRole,
    prompt: Option<&str>,
    conversation: Conversation,
) -> Vec<String> {
    let mut command: Vec<String> = own.to_vec();

    command.extend(["claude".to_owned(), ws.to_owned()]);
    command.extend(role.words().iter().map(|word| (*word).to_owned()));
    command.push("--".to_owned());

    match prompt.filter(|text| !text.is_empty()) {
        Some(text) => {
            if conversation == Conversation::Continue {
                command.push("--continue".to_owned());
            }
            command.extend(["--".to_owned(), text.to_owned()]);
        }
        None => command.push("--continue".to_owned()),
    }

    command
}

/// One reopen: the workspace, where Claude starts, the command that runs it and when.
#[derive(Clone, Copy, Debug)]
pub struct Reopen<'reopen> {
    pub ws: &'reopen str,
    pub cwd: &'reopen str,
    pub own: &'reopen [String],
    pub now_ms: u64,
    pub role: LaunchRole,
    pub prompt: Option<&'reopen str>,
    pub conversation: Conversation,
}

/// Bring Claude back into the tab when `plan_reopen` says so; `last_opened_ms` is when this process last opened one.
/// Returns whether a pane was opened.
pub fn ensure_agent_pane(
    mux: &dyn Mux,
    reopen: &Reopen<'_>,
    last_opened_ms: &mut Option<u64>,
) -> bool {
    let Some(plan) = plan_reopen(&mux.list_panes(), reopen.ws, reopen.now_ms, *last_opened_ms)
    else {
        return false;
    };

    for id in &plan.close {
        // a pane already gone is as good as closed
        match mux.close_pane(id) {
            true | false => {}
        }
    }
    let Some((anchor, direction)) = plan.open else {
        return false;
    };
    // a refused open is not retried until the cooldown ends either, since opening focuses the anchor pane
    *last_opened_ms = Some(reopen.now_ms);

    mux.new_pane(&NewPane {
        anchor,
        direction,
        title: pane_title(reopen.ws, "claude"),
        cwd: reopen.cwd.to_owned(),
        command: agent_command(
            reopen.own,
            reopen.ws,
            reopen.role,
            reopen.prompt,
            reopen.conversation,
        ),
        floating: false,
        size: None,
    })
}

#[cfg(test)]
mod tests {
    use ob_mux::tmux::{Direction, MuxPane};
    use pretty_assertions::assert_eq;

    use super::{Conversation, Plan, agent_command, plan_reopen};
    use crate::LaunchRole;

    fn pane(id: &str, tab: &str, title: &str, exited: bool) -> MuxPane {
        MuxPane {
            id: id.to_owned(),
            tab: tab.to_owned(),
            title: title.to_owned(),
            exited,
        }
    }

    fn tab(extra: &[MuxPane]) -> Vec<MuxPane> {
        let mut panes = vec![
            pane("%1", "w1", "sidebar", false),
            pane("%2", "w1", "w1 · top", false),
        ];
        panes.extend(extra.iter().cloned());

        panes
    }

    fn open(anchor: &str, direction: Direction) -> (String, Direction) {
        (anchor.to_owned(), direction)
    }

    #[test]
    fn claude_opens_left_of_the_diff_pane_else_the_terminal_else_under_the_top_panel() {
        let diff = pane("%3", "w1", "w1 · diff", false);
        let terminal = pane("%4", "w1", "w1 · terminal", false);

        assert_eq!(
            plan_reopen(&tab(&[diff, terminal.clone()]), "w1", 0, None),
            Some(Plan {
                close: vec![],
                open: Some(open("%3", Direction::Left))
            })
        );
        assert_eq!(
            plan_reopen(&tab(&[terminal]), "w1", 0, None),
            Some(Plan {
                close: vec![],
                open: Some(open("%4", Direction::Left))
            })
        );
        assert_eq!(
            plan_reopen(&tab(&[]), "w1", 0, None),
            Some(Plan {
                close: vec![],
                open: Some(open("%2", Direction::Down))
            })
        );
    }

    #[test]
    fn an_exited_claude_pane_is_cleared_even_when_there_is_nowhere_to_open() {
        let panes = vec![
            pane("%1", "w1", "sidebar", false),
            pane("%9", "w1", "w1 · claude", true),
            pane("%8", "w2", "w2 · claude", true),
        ];

        assert_eq!(
            plan_reopen(&panes, "w1", 0, None),
            Some(Plan {
                close: vec!["%9".to_owned()],
                open: None
            })
        );
    }

    #[test]
    fn nothing_is_opened_without_a_listed_sidebar_with_claude_running_or_inside_the_cooldown() {
        assert_eq!(
            plan_reopen(&[pane("%2", "w1", "w1 · top", false)], "w1", 0, None),
            None
        );
        assert_eq!(
            plan_reopen(
                &tab(&[pane("%5", "w1", "w1 · claude", false)]),
                "w1",
                0,
                None
            ),
            None
        );
        assert_eq!(plan_reopen(&tab(&[]), "w1", 19_999, Some(10_000)), None);
        assert!(plan_reopen(&tab(&[]), "w1", 20_000, Some(10_000)).is_some());
    }

    #[test]
    fn the_pane_command_starts_on_the_prompt_or_continues() {
        let own = vec!["ob".to_owned(), "--x".to_owned()];
        let words = |list: &[&str]| {
            list.iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            agent_command(
                &own,
                "w1",
                LaunchRole::Implementer,
                None,
                Conversation::Fresh
            ),
            words(&["ob", "--x", "claude", "w1", "--", "--continue"])
        );
        assert_eq!(
            agent_command(
                &own,
                "w1",
                LaunchRole::Implementer,
                Some("hi"),
                Conversation::Fresh
            ),
            words(&["ob", "--x", "claude", "w1", "--", "--", "hi"])
        );
        assert_eq!(
            agent_command(
                &own,
                "w1",
                LaunchRole::Implementer,
                Some("hi"),
                Conversation::Continue
            ),
            words(&["ob", "--x", "claude", "w1", "--", "--continue", "--", "hi"])
        );
        assert_eq!(
            agent_command(
                &own,
                "w1",
                LaunchRole::CheckWake,
                Some("hi"),
                Conversation::Continue
            ),
            words(&[
                "ob",
                "--x",
                "claude",
                "w1",
                "--role",
                "check-wake",
                "--",
                "--continue",
                "--",
                "hi"
            ])
        );
    }
}
