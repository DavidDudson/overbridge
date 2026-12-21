//! `overbridge layout pane <ws> <claude|terminal|diff>`: the claude, terminal and diff buttons of a tab.
//!
//! Claude is focused. Terminal and diff open on demand to the right of Claude and a second press closes them; the diff button
//! opens the viewer overlay instead of a column. `plan` decides from the listed panes, `run` carries it out.

use ob_mux::tmux::{Direction, MuxPane, NewPane};
use ob_ws::{find_pane, pane_title, repo_config};
use serde_json::Value;

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::layout::own_command;
use crate::state::{read_workspace, repo_names, require_ws};

const USAGE: &str = "usage: overbridge layout pane <workspace> <claude|terminal|diff> [--open] [--anchor <pane id>]";
const NO_CLAUDE: &str = "no claude pane in this tab";

/// What a press does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Focus(String),
    /// Close the pane, then focus Claude when the tab has it.
    Close {
        id: String,
        then: Option<String>,
    },
    Open {
        anchor: String,
        direction: Direction,
        title: String,
        floating: bool,
    },
}

/// The title of the diff viewer overlay.
fn overlay_title(ws: &str) -> String {
    format!("{} (viewer)", pane_title(ws, "diff"))
}

/// What pressing `kind` does in `ws`'s tab, or why nothing can be done.
fn plan(
    panes: &[MuxPane],
    ws: &str,
    kind: &str,
    own: Option<&str>,
    open_only: bool,
) -> Result<Step, &'static str> {
    let claude = find_pane(panes, ws, "claude");
    let then = claude.map(|pane| pane.id.clone());

    match kind {
        "claude" => claude
            .map(|pane| Step::Focus(pane.id.clone()))
            .ok_or(NO_CLAUDE),
        "diff" => {
            let title = overlay_title(ws);
            let open = panes
                .iter()
                .find(|pane| !pane.exited && pane.tab == ws && pane.title == title);

            Ok(open.map_or_else(
                || Step::Open {
                    anchor: own
                        .map(str::to_owned)
                        .or_else(|| then.clone())
                        .unwrap_or_default(),
                    direction: Direction::Right,
                    title,
                    floating: true,
                },
                |pane| {
                    if open_only {
                        Step::Focus(pane.id.clone())
                    } else {
                        Step::Close {
                            id: pane.id.clone(),
                            then: then.clone(),
                        }
                    }
                },
            ))
        }
        _ => {
            if let Some(open) = find_pane(panes, ws, kind) {
                if open_only {
                    return Ok(Step::Focus(open.id.clone()));
                }
                return Ok(Step::Close {
                    id: open.id.clone(),
                    then,
                });
            }
            let other = find_pane(panes, ws, "diff");
            let anchor = other.or(claude).ok_or(NO_CLAUDE)?;

            Ok(Step::Open {
                anchor: anchor.id.clone(),
                direction: if other.is_some() {
                    Direction::Down
                } else {
                    Direction::Right
                },
                title: pane_title(ws, kind),
                floating: false,
            })
        }
    }
}

/// The folder and command a pane opens with: a terminal in the first claimed repo's worktree (inside its dev shell when the repo has one), the viewer in the same folder.
fn start_in(ctx: &Ctx<'_>, ws: &str, kind: &str) -> Result<(String, Vec<String>), Failure> {
    let repos = repo_names(&read_workspace(ctx, ws)?)?;
    let dir = repos.first().map_or_else(
        || ctx.env.root.join(ws),
        |repo| ctx.env.root.join(ws).join(repo),
    );
    let own = own_command(ctx);
    let dir_text = dir.to_string_lossy().into_owned();

    if kind == "diff" {
        let viewer = ["diff", "viewer", "--ws", ws].map(str::to_owned);

        return Ok((dir_text, own.into_iter().chain(viewer).collect()));
    }
    let shelled = repos.first().filter(|repo| {
        repo_config(&ctx.env.root, &dir, repo)
            .ok()
            .and_then(|config| config.get("shell").cloned())
            .is_some_and(|shell| !matches!(shell, Value::Null | Value::Bool(false)))
    });
    let user_shell = (ctx.var)("SHELL").filter(|found| !found.is_empty());

    Ok((
        dir_text,
        terminal_command(own, shelled.map(String::as_str), ws, user_shell),
    ))
}

/// The terminal's command: the user's shell inside the repo's dev shell when the repo has one, else nothing (the multiplexer's default shell).
fn terminal_command(
    own: Vec<String>,
    shelled_repo: Option<&str>,
    ws: &str,
    user_shell: Option<String>,
) -> Vec<String> {
    let Some(repo) = shelled_repo else {
        return Vec::new();
    };
    let words = ["shell", repo, "--ws", ws, "--"].map(str::to_owned);

    own.into_iter()
        .chain(words)
        .chain([user_shell.unwrap_or_else(|| "sh".to_owned())])
        .collect()
}

/// `overbridge layout pane`.
pub(crate) fn run(ctx: &Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["anchor"], &["open"])?;
    let [ws, kind] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    if !matches!(kind.as_str(), "claude" | "terminal" | "diff") {
        return Err(Failure::say(USAGE));
    }
    let ws = require_ws(ctx, Some(ws))?;
    let panes = ctx.mux.list_panes();
    let step = plan(
        &panes,
        &ws,
        kind,
        parsed.value("anchor").or_else(|| ctx.mux.own_pane_id()),
        parsed.flag("open"),
    )
    .map_err(Failure::say)?;

    match step {
        // a pane that already has focus can refuse, and so can one that just closed
        Step::Focus(id) => match ctx.mux.focus_pane(&id) {
            true | false => {}
        },
        Step::Close { id, then } => {
            match ctx.mux.close_pane(&id) {
                true | false => {}
            }
            if let Some(claude) = then {
                match ctx.mux.focus_pane(&claude) {
                    true | false => {}
                }
            }
        }
        Step::Open {
            anchor,
            direction,
            title,
            floating,
        } => {
            let (cwd, command) = start_in(ctx, &ws, kind)?;
            let opened = ctx.mux.new_pane(&NewPane {
                anchor,
                direction,
                title,
                cwd,
                command,
                floating,
                size: None,
            });

            if !opened {
                return Err(Failure::say(format!("could not open {kind}")));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn pane(id: &str, title: &str) -> MuxPane {
        MuxPane {
            id: id.to_owned(),
            title: title.to_owned(),
            tab: "w1".to_owned(),
            exited: false,
        }
    }

    fn tab(extra: &[(&str, &str)]) -> Vec<MuxPane> {
        let mut panes = vec![pane("%1", "w1 · claude")];
        panes.extend(extra.iter().map(|(id, title)| pane(id, title)));
        panes
    }

    fn open(anchor: &str, direction: Direction, title: &str, floating: bool) -> Step {
        Step::Open {
            anchor: anchor.to_owned(),
            direction,
            title: title.to_owned(),
            floating,
        }
    }

    #[rstest]
    #[case::focus_claude(tab(&[]), "claude", Ok(Step::Focus("%1".to_owned())))]
    #[case::no_claude(vec![], "claude", Err(NO_CLAUDE))]
    #[case::terminal_opens_right(tab(&[]), "terminal", Ok(open("%1", Direction::Right, "w1 · terminal", false)))]
    #[case::terminal_under_the_diff_column(tab(&[("%2", "w1 · diff")]), "terminal", Ok(open("%2", Direction::Down, "w1 · terminal", false)))]
    #[case::second_press_closes(tab(&[("%3", "w1 · terminal")]), "terminal", Ok(Step::Close { id: "%3".to_owned(), then: Some("%1".to_owned()) }))]
    #[case::terminal_needs_claude(vec![], "terminal", Err(NO_CLAUDE))]
    #[case::diff_opens_the_overlay(tab(&[("%2", "w1 · diff")]), "diff", Ok(open("%1", Direction::Right, "w1 · diff (viewer)", true)))]
    #[case::diff_closes_the_overlay(tab(&[("%4", "w1 · diff (viewer)")]), "diff", Ok(Step::Close { id: "%4".to_owned(), then: Some("%1".to_owned()) }))]
    fn a_press_is_one_step(
        #[case] panes: Vec<MuxPane>,
        #[case] kind: &str,
        #[case] want: Result<Step, &str>,
    ) {
        assert_eq!(plan(&panes, "w1", kind, None, false), want);
    }

    #[rstest]
    #[case::no_dev_shell(None, Some("/bin/zsh"), &[])]
    #[case::dev_shell(Some("r"), Some("/bin/zsh"), &["ob", "shell", "r", "--ws", "w1", "--", "/bin/zsh"])]
    #[case::shell_unset(Some("r"), None, &["ob", "shell", "r", "--ws", "w1", "--", "sh"])]
    fn a_terminal_runs_the_users_shell_inside_the_dev_shell(
        #[case] repo: Option<&str>,
        #[case] user: Option<&str>,
        #[case] want: &[&str],
    ) {
        let got = terminal_command(vec!["ob".to_owned()], repo, "w1", user.map(str::to_owned));

        assert_eq!(got, want);
    }

    #[rstest]
    #[case::open_overlay_stays(tab(&[("%4", "w1 · diff (viewer)")]), "diff", Step::Focus("%4".to_owned()))]
    #[case::open_terminal_stays(tab(&[("%3", "w1 · terminal")]), "terminal", Step::Focus("%3".to_owned()))]
    #[case::closed_overlay_opens(tab(&[]), "diff", open("%1", Direction::Right, "w1 · diff (viewer)", true))]
    fn open_only_never_closes(#[case] panes: Vec<MuxPane>, #[case] kind: &str, #[case] want: Step) {
        assert_eq!(plan(&panes, "w1", kind, None, true), Ok(want));
    }

    #[test]
    fn the_overlay_opens_over_the_callers_own_pane() {
        assert_eq!(
            plan(&tab(&[]), "w1", "diff", Some("%9"), false),
            Ok(open("%9", Direction::Right, "w1 · diff (viewer)", true))
        );
    }
}
