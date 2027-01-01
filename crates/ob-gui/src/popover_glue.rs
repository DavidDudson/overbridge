//! The window glue of the hover popovers: their waits, what an open one reads, and what closes
//! them.

use std::time::Duration;

use gpui::Context;
use ob_gui_api::metrics::motion;

use super::popover_host::Moved;
use super::{Column, Overlay, Shell, header_host};
use crate::overlays::popover::{Delay, Input, Target, Timer};
use crate::pr_header;
use crate::tabs::Tab;

/// True when the open popover changed.
pub(super) fn feed(this: &mut Shell, input: Input, cx: &Context<'_, Shell>) -> bool {
    let fed = this.menus.popover.input(input);
    if let Some(timer) = fed.timer {
        wait(timer, cx);
    }
    if fed.changed {
        header_host::opened(this, cx);
    }

    fed.changed
}

fn wait(timer: Timer, cx: &Context<'_, Shell>) {
    let millis = match timer.delay {
        Delay::Open => motion::POPOVER_OPEN_MS,
        Delay::Close => motion::POPOVER_CLOSE_MS,
    };
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(u64::from(millis)))
            .await;
        this.update(cx, |shell, cx| elapsed(shell, timer, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn elapsed(this: &mut Shell, timer: Timer, cx: &mut Context<'_, Shell>) {
    let input = this
        .menus
        .popover
        .elapsed(timer, header_host::menu_shown(this));
    if feed(this, input, cx) {
        cx.notify();
    }
}

/// Forgets a trigger this draw leaves out.
pub(super) fn prune(this: &mut Shell, cx: &Context<'_, Shell>) {
    let gone: Vec<Target> = this
        .menus
        .popover
        .held()
        .filter(|target| !drawn(this, target))
        .cloned()
        .collect();
    for target in gone {
        feed(this, Input::Gone(target), cx);
    }
}

fn drawn(this: &Shell, target: &Target) -> bool {
    match target {
        Target::Checks => pr_header::lead(&header_host::header(this))
            .and_then(|pr| pr.checks.as_ref())
            .is_some_and(|checks| !checks.jobs.is_empty()),
        Target::Indicator(_) => this.tops.shown.is_some(),
        Target::LocalChecks => this
            .tops
            .shown
            .as_ref()
            .is_some_and(|top| !top.checks.is_empty()),
        Target::Usage => this
            .controller
            .panel_workspace()
            .is_some_and(|ws| this.shows_agent(ws) && this.heading.has_chips(ws)),
        Target::PrChecks(url) => {
            this.layers.overlay == Overlay::Tab(Tab::Mine)
                && this.tabs.prs().cards().iter().any(|section| {
                    section
                        .cards
                        .iter()
                        .any(|card| card.url == *url && card.checks.is_some())
                })
        }
        Target::Card(ws) => {
            this.controller.column_shown() == Column::List
                && this.layers.overlay != Overlay::Tab(Tab::Orchestrator)
                && this
                    .controller
                    .workspaces()
                    .cards()
                    .iter()
                    .any(|card| card.ws == *ws)
        }
    }
}

/// Closes what a screen change leaves behind, and follows a workspace switch.
pub(super) fn sync(this: &mut Shell, cx: &Context<'_, Shell>) {
    let now = (
        this.controller.screen(),
        this.controller.workspaces().focused().map(str::to_owned),
    );
    match this.menus.popover.moved(now) {
        Some(Moved::Screen) => {
            feed(this, Input::Dismiss, cx);
            header_host::close_menus(this);
        }
        Some(Moved::Workspace) => {
            feed(this, Input::Switched, cx);
        }
        None => {}
    }
}
