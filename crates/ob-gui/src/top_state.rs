use gpui::{ScrollStrategy, Task, UniformListScrollHandle};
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
    pub(crate) turns_scroll: UniformListScrollHandle,
    pub(crate) turns_shown: Option<usize>,
    pub(crate) details_open: bool,
    pub(crate) over_details: bool,
    pub(crate) indicators: Watch,
    pub(crate) checks: crate::local_checks::Held,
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

    pub(crate) fn prepare(&mut self) -> (TopView, Option<String>) {
        let (view, note) = self.host.view();

        (view, note.map(str::to_owned))
    }
}
