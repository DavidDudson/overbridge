//! The layout switch every diff header carries: unified, side by side or word diff.

use ob_gui_api::Theme;
use ob_gui_diff_gpui::{Command, Mode, Pick};

use crate::controls::segmented_control::SegmentedControl;
use crate::lucide::Lucide;

const LAYOUTS: [(Mode, Lucide, &str); 3] = [
    (Mode::Inline, Lucide::Rows2, "Unified"),
    (Mode::Split, Lucide::Columns2, "Side by side"),
    (Mode::Words, Lucide::WholeWord, "Word diff"),
];

/// The segments show `mode`; `picked` says what picking one runs.
pub(super) fn control(id: &'static str, mode: Mode, theme: &Theme) -> SegmentedControl {
    let shown = LAYOUTS
        .iter()
        .position(|(listed, ..)| *listed == mode)
        .unwrap_or(0);
    SegmentedControl::icons(
        id,
        LAYOUTS.map(|(_, icon, name)| (icon, name)),
        shown,
        theme,
    )
    .in_bar()
}

pub(super) fn picked(index: usize) -> Option<Pick> {
    LAYOUTS
        .get(index)
        .map(|(mode, ..)| Pick::Command(Command::Layout(*mode)))
}
