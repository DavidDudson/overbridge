//! The unified or side by side switch every diff header carries.

use ob_gui_api::Theme;
use ob_gui_diff_gpui::Mode;

use crate::controls::segmented_control::SegmentedControl;
use crate::lucide::Lucide;

/// Both segments run the same toggle: only the one not shown can be picked.
pub(super) fn control(id: &'static str, mode: Mode, theme: &Theme) -> SegmentedControl {
    let shown = usize::from(mode == Mode::Split);
    SegmentedControl::icons(
        id,
        [
            (Lucide::Rows2, "Unified"),
            (Lucide::Columns2, "Side by side"),
        ],
        shown,
        theme,
    )
    .in_bar()
}
