use gpui::{ScrollHandle, ScrollStrategy, Task, UniformListScrollHandle};
use ob_gui_views::TopView;

use crate::indicators::Watch;
use crate::pr_log::PrLog;
use crate::top_host::TopHost;
use crate::turns_host::TurnsHost;
use crate::worker::Link;

/// Whether the turns have the keyboard, wherever they are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnsKeys {
    Held,
    Free,
}

/// Dropping it stops the threads.
pub(crate) struct TopState {
    pub(crate) host: TopHost,
    pub(crate) turns: TurnsHost,
    pub(crate) turns_keys: TurnsKeys,
    pub(crate) scroll: ScrollHandle,
    pub(crate) turns_scroll: UniformListScrollHandle,
    pub(crate) turns_shown: Option<usize>,
    pub(crate) shown: Option<usize>,
    pub(crate) details_open: bool,
    pub(crate) over_details: bool,
    pub(crate) indicators: Watch,
    pub(crate) checks_open: bool,
    pub(crate) log: Option<PrLog>,
    pub(crate) link: Option<Link>,
    pub(crate) _listen: Option<Task<()>>,
}

impl TopState {
    pub(crate) fn follow_turn(&mut self, selected: Option<usize>) {
        if selected != self.turns_shown {
            if let Some(index) = selected {
                self.turns_scroll
                    .scroll_to_item(index, ScrollStrategy::Nearest);
            }
            self.turns_shown = selected;
        }
    }

    /// The list scrolls to the cursor's row when the cursor moved.
    pub(crate) fn prepare(&mut self) -> (TopView, Option<String>, ScrollHandle) {
        let (view, note) = self.host.view();
        let note = note.map(str::to_owned);
        if view.selected != self.shown {
            if let Some(index) = view.selected {
                self.scroll.scroll_to_item(index);
            }
            self.shown = view.selected;
        }

        (view, note, self.scroll.clone())
    }
}
