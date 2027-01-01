//! Where an edit's row takes you: its diff, the editor or the file on the forge.

use std::path::Path;

use gpui::{Context, WeakEntity, Window};
use ob_gui_diff::CodeRef;

use super::Shell;
use crate::thread::tool_call::ToolCall;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Jump {
    Diff,
    Editor,
    Web,
}

/// Wires the row of the edit `id` in the workspace `ws`.
pub(crate) fn offer(call: ToolCall, ws: &str, id: &str, shell: &WeakEntity<Shell>) -> ToolCall {
    let to = |jump| {
        let (shell, ws, id) = (shell.clone(), ws.to_owned(), id.to_owned());
        move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
            let _gone = shell.update(cx, |shell, cx| {
                jump_to(shell, (&ws, &id), jump, window, cx);
            });
        }
    };

    call.on_diff(to(Jump::Diff))
        .on_edit(to(Jump::Editor))
        .on_web(to(Jump::Web))
}

/// The repo folder and the path in it of a file under the workspace `ws`.
pub(crate) fn in_repo<'a>(path: &'a str, ws: &str) -> Option<(&'a str, &'a str)> {
    let (above, inside) = path.split_once(&format!("/{ws}/"))?;
    // overbridge's own folders, scratch among them, hold a folder per workspace too
    if above.contains("/.overbridge") {
        return None;
    }

    inside
        .split_once('/')
        .filter(|(repo, rest)| !repo.is_empty() && !rest.is_empty())
}

/// The file on the branch of the PR at `pr`, a `…/pull/<n>` address. It names no line: the pushed
/// branch may lag the checkout the line was counted in.
pub(crate) fn blob_url(pr: &str, branch: &str, path: &str) -> Option<String> {
    let (repo, _) = pr.rsplit_once("/pull/")?;
    let escaped = |part: &str| {
        part.replace('%', "%25")
            .replace(' ', "%20")
            .replace('#', "%23")
            .replace('?', "%3F")
    };

    Some(format!("{repo}/blob/{}/{}", escaped(branch), escaped(path)))
}

fn jump_to(
    shell: &mut Shell,
    (ws, id): (&str, &str),
    jump: Jump,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let found = shell
        .sdk
        .thread_mut(ws)
        .and_then(|thread| thread.edit_at(id).map(|at| (at.path.to_owned(), at.line)));
    let Some((path, line)) = found else {
        return;
    };
    match (jump, in_repo(&path, ws)) {
        (Jump::Editor, _) => shell.edit_path(ws, (Path::new(&path), line), window, cx),
        (Jump::Diff | Jump::Web, None) => shell.report(format!("{path} is in no repo of {ws}")),
        (Jump::Diff, Some((repo, inside))) => {
            let lines = line.and_then(|line| usize::try_from(line).ok());
            let code = CodeRef {
                repo: repo.to_owned(),
                pr: None,
                path: inside.to_owned(),
                old: false,
                lines: lines.map(|line| line..=line),
            };
            shell.show_code(ws, code, None, cx);
        }
        (Jump::Web, Some((repo, inside))) => match web_address(shell, ws, repo, inside) {
            Some(url) => cx.open_url(&url),
            None => {
                shell.reports.notice = Some(format!("No PR for {repo} yet"));
            }
        },
    }
    cx.notify();
}

/// None until the repo's claim in `ws` has a branch and a PR whose address is known.
fn web_address(shell: &Shell, ws: &str, repo: &str, path: &str) -> Option<String> {
    let claim = shell
        .controller
        .workspaces()
        .cards()
        .iter()
        .find(|card| card.ws == ws)?
        .claims
        .iter()
        .find(|claim| claim.repo == repo)?;
    let pr = shell.tabs.url_of(repo, claim.pr?)?;

    blob_url(pr, claim.branch.as_deref()?, path)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_path_is_split_into_its_repo_and_the_rest() {
        let cases = [
            ("/r/w1/app/src/a.rs", Some(("app", "src/a.rs"))),
            ("/r/w10/app/src/a.rs", None),
            ("/r/w1/CLAUDE.md", None),
            ("/r/.overbridge/tmp/w1/claude/a.md", None),
            ("/tmp/a.rs", None),
        ];
        for (path, want) in cases {
            assert_eq!(in_repo(path, "w1"), want, "{path}");
        }
    }

    #[test]
    fn a_blob_address_comes_from_the_pull_requests() {
        let cases = [
            (
                ("https://forge.test/o/r/pull/7", "src/a b.rs"),
                Some("https://forge.test/o/r/blob/feat/x/src/a%20b.rs"),
            ),
            (("https://forge.test/o/r", "a.rs"), None),
        ];
        for ((pr, path), want) in cases {
            assert_eq!(blob_url(pr, "feat/x", path).as_deref(), want);
        }
    }
}
