//! Opens a file of a diff, from any of the diff hosts, in the window's editor or the IDE.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{Context, IntoElement as _, Window};
use ob_env::editors::ide_argv;
use ob_gui_api::Theme;
use ob_gui_api::control_ids::{DIFF_OPEN_EDITOR, DIFF_OPEN_IDE};
use ob_gui_diff_gpui::{DiffPane, FileKey, OnPick, OpenIn, Pick, RowMenu};

use super::{MENU_READ, Shell, panel_glue};
use crate::overlays::context_menu::{ContextMenu, Entry, Item};
use crate::{launch, more_menu};

/// A file of a diff, and where to open it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Asked<F = usize> {
    pub(super) file: F,
    pub(super) line: Option<usize>,
    pub(super) target: OpenIn,
}

/// The right click menu of a diff row. `id` keeps the panes' menus apart.
pub(super) fn row_menu(id: &'static str, theme: &Theme, on_pick: &OnPick) -> RowMenu {
    let (theme, on_pick) = (theme.clone(), Rc::clone(on_pick));

    Rc::new(move |at, row| {
        let entries = [
            ("Open in editor", DIFF_OPEN_EDITOR, OpenIn::Editor),
            ("Open in IDE", DIFF_OPEN_IDE, OpenIn::Ide),
        ]
        .into_iter()
        .map(|(label, control, target)| {
            let on_pick = Rc::clone(&on_pick);
            let pick = Pick::Open {
                file: at.file,
                line: at.line,
                target,
            };
            Entry::Item(Item::new(label).on_press(control, move |window, cx| {
                on_pick(pick, window, cx);
            }))
        })
        .collect();

        ContextMenu::new((id, at.row), row, entries, &theme).into_any_element()
    })
}

/// The path on disk of `file` of `pane` in workspace `ws`. None if the change deleted it.
fn in_workspace(
    root: &Path,
    ws: &str,
    claimed: &[&str],
    pane: &DiffPane,
    file: FileKey,
) -> Option<PathBuf> {
    let (repo, path) = pane.location(pane.find(file)?)?;

    Some(root.join(ws).join(folder_of(repo, claimed)).join(path))
}

/// A review names a repo `owner/name`, and its folder is the name, unless the
/// workspace's one claimed repo is registered under another.
fn folder_of<'a>(repo: &'a str, claimed: &[&'a str]) -> &'a str {
    let name = repo.rsplit('/').next().unwrap_or_default();
    match claimed {
        [only] if *only != name => only,
        _ => name,
    }
}

/// From the diff panel over the focused workspace.
pub(super) fn from_panel(
    shell: &mut Shell,
    asked: Asked<FileKey>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    let Some(ws) = shell
        .diff
        .over
        .peek
        .state
        .open(&ws)
        .map(|open| open.ws.clone())
    else {
        return;
    };
    let Some(path) = shell
        .diff
        .over
        .peek
        .pane
        .as_ref()
        .and_then(|pane| in_workspace(&shell.launched.root, &ws, &[], pane, asked.file))
    else {
        return;
    };
    if asked.target == OpenIn::Editor {
        if editor_is_open(shell, &ws) {
            return;
        }
        panel_glue::close_panel(shell, cx);
    }
    open(shell, (&ws, &path), (asked.line, asked.target), window, cx);
}

/// From the review diff, whose files are in the review workspace.
pub(super) fn from_review(
    shell: &mut Shell,
    asked: Asked<FileKey>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let Some(ws) = shell.tabs.prs().review_workspace().map(str::to_owned) else {
        shell.reports.notice = Some("Open the review workspace first".to_owned());
        cx.notify();
        return;
    };
    let claimed: Vec<&str> = shell
        .controller
        .workspaces()
        .cards()
        .iter()
        .filter(|card| card.ws == ws)
        .flat_map(|card| &card.claims)
        .map(|claim| claim.repo.as_str())
        .collect();
    let Some(path) = shell
        .reviews
        .diff
        .pane()
        .and_then(|pane| in_workspace(&shell.launched.root, &ws, &claimed, pane, asked.file))
    else {
        return;
    };
    if !path.exists() {
        shell.report(format!("{} is not checked out in {ws}", path.display()));
        cx.notify();
        return;
    }
    if asked.target == OpenIn::Editor {
        shell.go_to(&ws, window, cx);
        if shell.controller.workspaces().focused() != Some(ws.as_str()) {
            shell.report(format!("{ws} is not open"));
            return;
        }
        if editor_is_open(shell, &ws) {
            return;
        }
    }
    open(shell, (&ws, &path), (asked.line, asked.target), window, cx);
}

fn editor_is_open(shell: &mut Shell, ws: &str) -> bool {
    let open = shell.diff.over.back.contains_key(ws);
    if open {
        shell.reports.notice = Some("Close the open editor first".to_owned());
    }
    open
}

fn open(
    shell: &mut Shell,
    (ws, path): (&str, &Path),
    (line, target): (Option<usize>, OpenIn),
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let line = line.and_then(|number| u32::try_from(number).ok());
    match target {
        OpenIn::Editor => shell.edit_over_diff(ws.to_owned(), (path, line), window, cx),
        OpenIn::Ide => ide(shell, ws, path, line, cx),
    }
    cx.notify();
}

/// Starts the IDE the workspace's menu names, off the UI thread.
pub(super) fn ide(
    shell: &Shell,
    ws: &str,
    path: &Path,
    line: Option<u32>,
    cx: &Context<'_, Shell>,
) {
    let Some(daemon) = shell.reach.daemon.clone() else {
        return;
    };
    let (ws, file) = (ws.to_owned(), path.to_string_lossy().into_owned());
    cx.spawn(async move |this, cx| {
        let started = cx
            .background_executor()
            .spawn(async move {
                let menu = more_menu::read(&daemon.within(MENU_READ), &ws)?;
                let command = menu.editor.ok_or("no editor set")?.argv;
                let argv = ide_argv(&command, &menu.dir, &file, line);

                launch::detached(&argv, &menu.dir)
            })
            .await;
        if let Err(message) = started {
            this.update(cx, |shell, cx| {
                shell.report(message);
                cx.notify();
            })
            .unwrap_or_default();
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_review_file_is_looked_for_in_the_claimed_folder() {
        let cases: [(&[&str], &str); 4] = [
            (&["web-app"], "web-app"),
            (&["web"], "web"),
            (&[], "web-app"),
            (&["web", "api"], "web-app"),
        ];

        for (claimed, want) in cases {
            assert_eq!(folder_of("acme/web-app", claimed), want, "{claimed:?}");
        }
    }
}
