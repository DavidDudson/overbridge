//! The window glue of the hover popovers: their waits, what an open one reads, and what closes
//! them.

use std::time::Duration;

use gpui::Context;
use ob_gui_api::metrics::motion;

use super::{Shell, header_host};
use crate::overlays::popover::{Delay, Input, Popovers, Target, Timer};
use crate::screens::Screen;

#[derive(Debug, Default)]
pub(super) struct PopoverHost {
    popovers: Popovers,
    /// The screen and workspace the popover opened over.
    at: Option<(Screen, Option<String>)>,
}

impl PopoverHost {
    pub(super) const fn open(&self) -> Option<&Target> {
        self.popovers.open()
    }
}

/// True when the open popover changed.
pub(super) fn feed(this: &mut Shell, input: Input, cx: &Context<'_, Shell>) -> bool {
    let before = this.popover.open().cloned();
    let (next, timer) = std::mem::take(&mut this.popover.popovers).input(input);
    this.popover.popovers = next;
    if let Some(timer) = timer {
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
    let changed = this.popover.open() != before.as_ref();
    if changed {
        header_host::opened(this, cx);
    }

    changed
}

fn elapsed(this: &mut Shell, timer: Timer, cx: &mut Context<'_, Shell>) {
    // a menu that a press opened outranks a resting pointer
    let input = if timer.delay == Delay::Open && header_host::menu_shown(this) {
        Input::Dismiss
    } else {
        Input::Elapsed(timer)
    };
    if feed(this, input, cx) {
        cx.notify();
    }
}

/// Closes what a screen change leaves behind, and follows a workspace switch.
pub(super) fn sync(this: &mut Shell, cx: &Context<'_, Shell>) {
    let now = (
        this.controller.screen(),
        this.controller.workspaces().focused().map(str::to_owned),
    );
    let before = this.popover.at.replace(now.clone());
    let Some(before) = before else {
        return;
    };
    if before.0 != now.0 {
        feed(this, Input::Dismiss, cx);
        header_host::close_menus(this);
    } else if before.1 != now.1 {
        feed(this, Input::Switched, cx);
    }
}
