//! The state of the shell's window: what it was opened with, the platform window and its frames.

use std::path::PathBuf;
use std::time::Instant;

use gpui::{AnyWindowHandle, FocusHandle, Task};
use ob_gui_api::Theme;
use ob_gui_views::GuiViewsSection;

use crate::frame_stats::FrameStats;
use crate::options::Options;
use crate::perf_view;
use crate::worker::Settings;

/// What the window was opened with.
pub(super) struct Launched {
    pub(super) options: Options,
    pub(super) theme: Theme,
    pub(super) settings: Settings,
    /// The `gui-views` section as served at start.
    pub(super) section: GuiViewsSection,
    pub(super) root: PathBuf,
}

/// The platform window.
pub(super) struct WindowState {
    /// For a finished read that moves the keyboard.
    pub(super) handle: AnyWindowHandle,
    pub(super) focus: FocusHandle,
    /// The window title last set, so the platform is told only when it changes.
    pub(super) title: String,
    /// Dropping it stops the theme watch from reaching the window.
    pub(super) _theme_task: Option<Task<()>>,
}

/// What is drawn and measured, frame by frame.
pub(super) struct Frames {
    pub(super) started: Instant,
    pub(super) reported: bool,
    pub(super) stats: FrameStats,
    pub(super) bench: Option<Task<()>>,
    pub(super) perf_widgets: perf_view::Widgets,
}
