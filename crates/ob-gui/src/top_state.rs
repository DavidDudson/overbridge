//! The top pane of the workspace in focus with the turns beside it, and the threads that feed them.

use gpui::{ScrollHandle, Task};
use ob_gui_views::TopView;

use crate::top_host::TopHost;
use crate::turns_host::TurnsHost;
use crate::worker::Link;

/// The top pane of the workspace in focus, with the threads that feed it. Dropping it stops them.
pub(crate) struct TopState {
    pub(crate) host: TopHost,
    /// The turns of the same workspace, beside the top pane.
    pub(crate) turns: TurnsHost,
    /// Whether the keyboard is with the turns panel.
    pub(crate) turns_focused: bool,
    pub(crate) scroll: ScrollHandle,
    /// Keeps the turn under the cursor in view.
    pub(crate) turns_scroll: ScrollHandle,
    pub(crate) shown: Option<usize>,
    pub(crate) _link: Option<Link>,
    pub(crate) _listen: Option<Task<()>>,
}

impl TopState {
    /// What to draw now; the list scrolls to the cursor's row when the cursor moved.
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
