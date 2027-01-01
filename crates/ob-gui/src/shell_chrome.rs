//! The state of the shell's chrome: what lies over the panes, what it reports, its title bar menus
//! and popover, and its scroll positions.

use gpui::{ScrollHandle, SharedString};

use super::popover_host::PopoverHost;
use super::{Cover, Dialog, Overlay, PaletteState, PaneScrolls};
use crate::error_log::ErrorLog;
use crate::{milestones, needed};

/// What is drawn over the panes, and what opening it remembers.
pub(super) struct Layers {
    pub(super) overlay: Overlay,
    pub(super) cover: Cover,
    pub(super) dialog: Dialog,
    pub(super) palette: Option<PaletteState>,
    /// Newest first.
    pub(super) recents: Vec<SharedString>,
    pub(super) shortcuts_scroll: ScrollHandle,
    /// Opened by `?`, so the shell had the keyboard and keeps it when the sheet closes.
    pub(super) shortcuts_by_key: bool,
}

impl Default for Layers {
    fn default() -> Self {
        Self {
            overlay: Overlay::None,
            cover: Cover::None,
            dialog: Dialog::Closed,
            palette: None,
            recents: Vec::new(),
            shortcuts_scroll: ScrollHandle::new(),
            shortcuts_by_key: false,
        }
    }
}

#[derive(Default)]
pub(super) struct Reports {
    /// A prompt for the next key, or why an action failed.
    pub(super) notice: Option<String>,
    pub(super) errors: ErrorLog,
}

#[derive(Default)]
pub(super) struct Menus {
    pub(super) needed: needed::Menu,
    pub(super) milestones: milestones::Menu,
    pub(super) popover: PopoverHost,
}

#[derive(Default)]
pub(super) struct Scrolls {
    pub(super) list: ScrollHandle,
    pub(super) gallery: ScrollHandle,
    pub(super) panes: PaneScrolls,
}
