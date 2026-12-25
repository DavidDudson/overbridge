use gpui::{ScrollHandle, Task};
use ob_gui_views::TopView;

use crate::pr_log::PrLog;
use crate::top_host::TopHost;
use crate::turns_host::TurnsHost;
use crate::worker::Link;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawer {
    Shut,
    Open,
    Focused,
}

/// Dropping it stops the threads.
pub(crate) struct TopState {
    pub(crate) host: TopHost,
    pub(crate) turns: TurnsHost,
    pub(crate) drawer: Drawer,
    pub(crate) scroll: ScrollHandle,
    pub(crate) turns_scroll: ScrollHandle,
    pub(crate) shown: Option<usize>,
    pub(crate) details_open: bool,
    pub(crate) over_details: bool,
    pub(crate) log: Option<PrLog>,
    pub(crate) link: Option<Link>,
    pub(crate) _listen: Option<Task<()>>,
}

impl TopState {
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
