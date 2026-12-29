//! The Repos screen in the shell: what picking a repo reads, and what its page's presses do.

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement as _};
use ob_gui_views::ViewKey;

use super::{Shell, header_host, new_workspace};
use crate::repos_page::{self, Intent};
use crate::repos_view::{self, OnIntent};
use crate::tabs::Tab;

/// Reading the view is what keeps obd syncing the checkout, so only the page shown reads it.
pub(super) fn read_checkout(shell: &Shell, cx: &Context<'_, Shell>) {
    if let (Some(Tab::Repos), Some(repo)) = (shell.open_tab(), &shell.repos.picked) {
        shell.read_view(ViewKey::Checkout(repo.clone()), cx);
    }
}

/// A repo view moved under the server; returns false, since the read itself redraws.
pub(super) fn stale(shell: &Shell, key: &ViewKey, cx: &Context<'_, Shell>) -> bool {
    if let ViewKey::Checkout(repo) = key {
        if shell.repos.picked.as_deref() == Some(repo.as_str()) {
            read_checkout(shell, cx);
        }

        return false;
    }
    read_checkout(shell, cx);
    shell.reread_open(Tab::Repos, cx)
}

pub(super) fn pick(shell: &mut Shell, repo: Option<String>, cx: &mut Context<'_, Shell>) {
    shell.repos.pick(repo);
    read_checkout(shell, cx);
    cx.notify();
}

pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let on_intent: OnIntent = Rc::new(move |intent, window, cx| {
        let _gone = weak.update(cx, |shell, cx| match intent {
            Intent::Pick(repo) => pick(shell, repo, cx),
            Intent::Toggle(row) => header_host::press_app(shell, &row, cx),
            Intent::Edit { editor, dir } => {
                if let Err(why) = repos_page::edit(&editor, &dir) {
                    shell.report(why);
                    cx.notify();
                }
            }
            Intent::NewWorkspace(repo) => new_workspace::open_on(shell, &repo, window, cx),
        });
    });
    repos_view::screen(&shell.repos, &shell.running.model, &shell.theme, &on_intent)
        .into_any_element()
}
