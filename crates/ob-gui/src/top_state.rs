use gpui::{ScrollHandle, Task};
use ob_gui_views::TopView;

use crate::indicators::Watch;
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

impl Drawer {
    pub(crate) const fn toggled(self) -> Self {
        match self {
            Self::Focused => Self::Shut,
            Self::Shut | Self::Open => Self::Focused,
        }
    }

    pub(crate) const fn with_focus(self, focused: bool) -> Self {
        match (self, focused) {
            (_, true) => Self::Focused,
            (Self::Focused, false) => Self::Open,
            (kept, false) => kept,
        }
    }
}

/// Dropping it stops the threads.
pub(crate) struct TopState {
    pub(crate) host: TopHost,
    pub(crate) turns: TurnsHost,
    pub(crate) drawer: Drawer,
    pub(crate) scroll: ScrollHandle,
    pub(crate) turns_scroll: ScrollHandle,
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
                self.turns_scroll.scroll_to_item(index);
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

#[cfg(test)]
mod tests {
    use super::Drawer::{self, Focused, Open, Shut};

    #[test]
    fn the_drawer_opens_focused_and_blurs_without_shutting() {
        let toggled = [(Shut, Focused), (Open, Focused), (Focused, Shut)];
        for (from, want) in toggled {
            assert_eq!(Drawer::toggled(from), want, "{from:?}");
        }
        let blurred = [(Shut, Shut), (Open, Open), (Focused, Open)];
        for (from, want) in blurred {
            assert_eq!(from.with_focus(false), want, "{from:?}");
        }
    }
}
