//! The header's "Open in IDE" button and the repo list under it.

use gpui::{Context, Div, Window, div};
use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
use ob_gui_api::control_ids::{HEADER_IDE, HEADER_IDE_REPO};
use ob_proto::gui::TopProject;

use crate::controls::icon_button::IconButton;
use crate::launch;
use crate::lucide::Lucide;
use crate::overlays::context_menu::{Dropped, Entry, Item};
use crate::project_menu::{self, Pick};

use super::{Shell, more_host};

#[derive(Default)]
pub(super) struct ProjectList {
    pub(super) open: Option<(String, Dropped)>,
    was_open: bool,
}

/// Keeps another workspace's list from hanging under this header.
pub(super) fn close_elsewhere(this: &mut Shell, ws: &str) {
    if this
        .more
        .projects
        .open
        .as_ref()
        .is_some_and(|(open, _)| open != ws)
    {
        this.more.projects.open = None;
    }
}

pub(super) fn button(this: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Div {
    let shell = cx.entity().downgrade();
    let asked = ws.to_owned();
    let button = IconButton::new(
        "project-ide",
        Lucide::CodeXml,
        "Open in IDE",
        &this.launched.theme,
    )
    .on_press(HEADER_IDE, move |_, window, cx| {
        let _gone = shell.update(cx, |shell, cx| press(shell, &asked, window, cx));
    });
    let pressed = cx.weak_entity();
    let button = div()
        .capture_any_mouse_down(move |_, _, cx| {
            let _gone = pressed.update(cx, |shell, _| {
                shell.more.projects.was_open = shell.more.projects.open.is_some();
            });
        })
        .child(button);

    div()
        .relative()
        .flex_none()
        .flex()
        .flex_col()
        .items_end()
        .child(button)
        .children(
            this.more
                .projects
                .open
                .as_ref()
                .map(|(_, list)| list.hanging(&this.launched.theme)),
        )
}

fn press(this: &mut Shell, ws: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    this.reports.notice = None;
    // a press on the button of an open list only closes it
    if !std::mem::take(&mut this.more.projects.was_open) {
        let read = this
            .more
            .top_menu
            .as_ref()
            .filter(|(read, _)| read == ws)
            .map(|(_, menu)| menu);
        match project_menu::pick(read) {
            Pick::Open(project) => {
                let project = project.clone();
                open(this, &project);
            }
            Pick::Choose(projects) => {
                let entries = entries(projects, cx);
                let list =
                    Dropped::open(&entries, &this.launched.theme, window, cx, |shell, cx| {
                        shell.more.projects.open = None;
                        cx.notify();
                    });
                this.more.projects.open = Some((ws.to_owned(), list));
            }
            Pick::Say(why) => this.reports.notice = Some(why),
            Pick::Fail(why) => this.report(why),
        }
        // for the next press, as repos and config change
        more_host::read_menu(this, ws, cx);
    }
    cx.notify();
}

fn entries(projects: &[TopProject], cx: &Context<'_, Shell>) -> Vec<Entry> {
    projects
        .iter()
        .map(|project| {
            let (shell, project) = (cx.entity().downgrade(), project.clone());
            let item = Item::new(project_menu::label(&project));

            Entry::Item(item.on_press(HEADER_IDE_REPO, move |window, cx| {
                let _gone = shell.update(cx, |shell, cx| {
                    open(shell, &project);
                    shell.focus_pane(window, cx);
                    cx.notify();
                });
            }))
        })
        .collect()
}

fn open(this: &mut Shell, project: &TopProject) {
    match project_menu::argv(project) {
        Ok(argv) => {
            if let Err(message) = launch::detached(&argv, &project.dir) {
                this.report(project_menu::launch_failed(project, &message));
            }
        }
        Err(why) => this.reports.notice = Some(why),
    }
}
