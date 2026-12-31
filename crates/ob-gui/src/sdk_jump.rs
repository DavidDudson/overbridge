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
    let (_, inside) = path.split_once(&format!("/{ws}/"))?;

    inside
        .split_once('/')
        .filter(|(repo, rest)| !repo.is_empty() && !rest.is_empty())
}

/// The file on the branch of the PR at `pr`, a `…/pull/<n>` address.
pub(crate) fn blob_url(pr: &str, branch: &str, path: &str, line: Option<u32>) -> Option<String> {
    let (repo, _) = pr.rsplit_once("/pull/")?;
    let escaped = |part: &str| {
        part.replace('%', "%25")
            .replace(' ', "%20")
            .replace('#', "%23")
            .replace('?', "%3F")
    };
    let at = line.map_or_else(String::new, |line| format!("#L{line}"));

    Some(format!(
        "{repo}/blob/{}/{}{at}",
        escaped(branch),
        escaped(path)
    ))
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
    let Some((repo, inside)) = in_repo(&path, ws) else {
        shell.report(format!("{path} is outside the workspace"));
        cx.notify();
        return;
    };
    match jump {
        Jump::Diff => {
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
        Jump::Editor => shell.edit_path(ws, (Path::new(&path), line), window, cx),
        Jump::Web => match web_address(shell, ws, repo, inside, line) {
            Some(url) => cx.open_url(&url),
            None => {
                shell.notice = Some(format!("No PR for {repo} yet"));
            }
        },
    }
    cx.notify();
}

/// None until the repo's claim in `ws` has a branch and a PR whose address is known.
fn web_address(
    shell: &Shell,
    ws: &str,
    repo: &str,
    path: &str,
    line: Option<u32>,
) -> Option<String> {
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

    blob_url(pr, claim.branch.as_deref()?, path, line)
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
                ("https://github.com/o/r/pull/7", "src/a b.rs", Some(3)),
                Some("https://github.com/o/r/blob/feat/x/src/a%20b.rs#L3"),
            ),
            (
                ("https://github.com/o/r/pull/7", "a.rs", None),
                Some("https://github.com/o/r/blob/feat/x/a.rs"),
            ),
            (("https://github.com/o/r", "a.rs", None), None),
        ];
        for ((pr, path, line), want) in cases {
            assert_eq!(blob_url(pr, "feat/x", path, line).as_deref(), want);
        }
    }
}
