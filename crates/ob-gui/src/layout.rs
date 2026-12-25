//! A narrow window has no turns column; Alt-N shows the turns where the top pane is.

use ob_gui_api::metrics::size;

/// At most.
const TOP_SHARE: f32 = 0.45;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Turns {
    Beside(f32),
    /// While they have the keyboard.
    InPlaceOfTop,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TopRow {
    Both { turns_width: f32 },
    TopOnly,
    TurnsOnly,
}

impl Turns {
    pub(crate) const fn row(self, turns_focused: bool) -> TopRow {
        match self {
            Self::Beside(turns_width) => TopRow::Both { turns_width },
            Self::InPlaceOfTop if turns_focused => TopRow::TurnsOnly,
            Self::InPlaceOfTop => TopRow::TopOnly,
        }
    }
}

/// Logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub(crate) sidebar: f32,
    pub(crate) top: f32,
    pub(crate) turns: Turns,
    pub(crate) diff: Option<f32>,
    pub(crate) panel: f32,
    pub(crate) detail: f32,
}

const DIFF_FILES: f32 = 372.0;

pub(crate) fn diff_files(width: f32) -> f32 {
    DIFF_FILES.min(width * 0.35)
}

/// The configured list width and top pane height are upper limits.
pub(crate) fn layout(
    width: f32,
    height: f32,
    list_width: u16,
    top_height: u16,
    collapsed: bool,
) -> Layout {
    let narrow = width <= f32::from(size::NARROW);
    let sidebar = if collapsed {
        f32::from(size::RAIL)
    } else if narrow {
        f32::from(list_width.min(size::SIDEBAR_NARROW))
    } else {
        f32::from(list_width)
    };
    let turns = if narrow {
        Turns::InPlaceOfTop
    } else {
        Turns::Beside(f32::from(size::TURNS).min((width - sidebar) / 2.0))
    };

    Layout {
        sidebar,
        top: f32::from(top_height).min(height * TOP_SHARE),
        turns,
        diff: (!narrow).then(|| f32::from(size::DIFF_PANEL).min((width - sidebar) / 2.0)),
        panel: f32::from(size::DIFF_PANEL).min((width - sidebar) / 2.0),
        detail: f32::from(size::DETAIL_PANEL).min((width - sidebar) / 3.0),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_columns_follow_the_window() {
        let cases = [
            (
                (1280.0, 720.0, 360, 300),
                (
                    360.0,
                    300.0,
                    Turns::Beside(420.0),
                    Some(432.0),
                    432.0,
                    300.0,
                ),
            ),
            (
                (1101.0, 800.0, 360, 300),
                (
                    360.0,
                    300.0,
                    Turns::Beside(370.5),
                    Some(370.5),
                    370.5,
                    247.0,
                ),
            ),
            (
                (1100.0, 800.0, 360, 300),
                (272.0, 300.0, Turns::InPlaceOfTop, None, 414.0, 276.0),
            ),
            (
                (800.0, 500.0, 360, 300),
                (272.0, 225.0, Turns::InPlaceOfTop, None, 264.0, 176.0),
            ),
            (
                (900.0, 800.0, 240, 200),
                (240.0, 200.0, Turns::InPlaceOfTop, None, 330.0, 220.0),
            ),
        ];
        for ((width, height, list, top), (sidebar, height_of_top, turns, diff, panel, detail)) in
            cases
        {
            let expected = Layout {
                panel,
                detail,
                sidebar,
                top: height_of_top,
                turns,
                diff,
            };
            assert_eq!(
                layout(width, height, list, top, false),
                expected,
                "{width}x{height}"
            );
        }
    }

    #[test]
    fn the_rail_keeps_its_own_width_and_leaves_the_turns_the_rest() {
        let cases = [
            (1280.0, 52.0, Turns::Beside(420.0)),
            (800.0, 52.0, Turns::InPlaceOfTop),
        ];
        for (width, sidebar, turns) in cases {
            let sizes = layout(width, 800.0, 360, 300, true);
            assert_eq!((sizes.sidebar, sizes.turns), (sidebar, turns), "{width}");
        }
    }

    #[test]
    fn a_narrow_window_shows_the_turns_while_they_have_the_keyboard() {
        let beside = TopRow::Both { turns_width: 420.0 };
        let cases = [
            (Turns::Beside(420.0), false, beside),
            (Turns::Beside(420.0), true, beside),
            (Turns::InPlaceOfTop, false, TopRow::TopOnly),
            (Turns::InPlaceOfTop, true, TopRow::TurnsOnly),
        ];
        for (turns, focused, expected) in cases {
            assert_eq!(turns.row(focused), expected, "{turns:?} {focused}");
        }
    }
}
