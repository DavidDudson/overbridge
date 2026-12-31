use ob_gui_api::control_ids::{ControlId, SPLIT_SHOW_BOTH, SPLIT_SHOW_LEFT, SPLIT_SHOW_RIGHT};
use ob_gui_api::metrics::{running, size};
use serde::{Deserialize, Serialize};

use crate::sides::Side;

/// Logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub(crate) sidebar: f32,
    pub(crate) diff: Option<f32>,
    pub(crate) detail: Option<f32>,
}

const DIFF_FILES: f32 = 372.0;

impl Layout {
    /// The diff column at the user's split, none when both sides do not fit.
    pub(crate) fn with_split(self, split: Split, width: f32) -> Self {
        let main = width - self.sidebar;
        let column = |split_at: f32| match split.shows {
            Shows::Right => main - f32::from(size::SPLIT_RAIL),
            Shows::Both | Shows::Left => split_at,
        };

        Self {
            diff: self.diff.and_then(|_| split.diff_width(main).map(column)),
            ..self
        }
    }

    /// Room in the agent's header for its own buttons; the diff's header holds the same two choices.
    pub(crate) fn agent_roomy(self, shows: Shows, width: f32) -> bool {
        let diff = match shows {
            Shows::Left => 0.0,
            Shows::Both | Shows::Right => self.diff.unwrap_or_default(),
        };

        width - self.sidebar - diff >= f32::from(size::SPLIT_AGENT_ROOMY)
    }
}

/// The sides of the main split on screen. Hiding one is maximizing the other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Shows {
    #[default]
    Both,
    Left,
    Right,
}

impl Shows {
    pub(crate) const fn control(self) -> ControlId {
        match self {
            Self::Both => SPLIT_SHOW_BOTH,
            Self::Left => SPLIT_SHOW_LEFT,
            Self::Right => SPLIT_SHOW_RIGHT,
        }
    }

    pub(crate) const fn only(side: Side) -> Self {
        match side {
            Side::Left => Self::Left,
            Side::Right => Self::Right,
        }
    }

    pub(crate) fn includes(self, side: Side) -> bool {
        self == Self::Both || self == Self::only(side)
    }
}

/// The diff's share of the main area. `None` is the default width.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Split {
    diff: Option<f32>,
    #[serde(default)]
    pub(crate) shows: Shows,
}

impl Split {
    /// The split after the divider is dragged `diff` pixels from the right of a `main` wide area.
    pub(crate) fn dragged(diff: f32, main: f32) -> Self {
        Self {
            diff: within(diff, main).map(|width| width / main),
            shows: Shows::Both,
        }
    }

    /// None when `main` cannot hold both minimum widths.
    pub(crate) fn diff_width(self, main: f32) -> Option<f32> {
        let default = || f32::from(size::DIFF_PANEL).min(main / 2.0);

        within(self.diff.map_or_else(default, |share| share * main), main)
    }
}

fn within(diff: f32, main: f32) -> Option<f32> {
    let least = f32::from(size::SPLIT_DIFF_MIN);
    let most = main - f32::from(size::SPLIT_AGENT_MIN);

    (most >= least).then(|| diff.clamp(least, most))
}

/// The Claude panel beside the review diff, in the `area` right of the sidebar. None where the diff would be left
/// under its minimum.
pub(crate) fn review_agent_width(area: f32) -> Option<f32> {
    let least = f32::from(size::SPLIT_AGENT_MIN);
    let most = (area - f32::from(size::REVIEW_DIFF_MIN)).min(f32::from(size::SPLIT_AGENT_ROOMY));

    (most >= least).then(|| (area * 0.35).clamp(least, most))
}

pub(crate) fn diff_files(width: f32) -> f32 {
    DIFF_FILES.min(width * 0.35)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelPlace {
    Beside,
    Below,
}

pub(crate) fn running_panel(width: f32, sidebar: f32) -> PanelPlace {
    if width - sidebar >= running::TABLE_MIN + running::PANEL {
        PanelPlace::Beside
    } else {
        PanelPlace::Below
    }
}

/// What stands left of the main area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Column {
    List,
    Rail,
    Hidden,
}

/// The configured list width is an upper limit.
pub(crate) fn layout(width: f32, list_width: u16, column: Column) -> Layout {
    let narrow = width <= f32::from(size::NARROW);
    let sidebar = match column {
        Column::Hidden => 0.0,
        Column::Rail => f32::from(size::RAIL),
        Column::List if narrow => f32::from(list_width.min(size::SIDEBAR_NARROW)),
        Column::List => {
            let split = f32::from(size::SPLIT_AGENT_MIN + size::SPLIT_DIFF_MIN);
            f32::from(list_width).min(width - split)
        }
    };

    Layout {
        sidebar,
        diff: Split::default().diff_width(width - sidebar),
        detail: (!narrow).then(|| f32::from(size::DETAIL_PANEL).min((width - sidebar) / 3.0)),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_app_panel_sits_beside_the_table_only_when_both_fit() {
        assert_eq!(running_panel(1424.0, 260.0), PanelPlace::Beside);
        assert_eq!(running_panel(1423.0, 260.0), PanelPlace::Below);
    }

    #[test]
    fn a_wide_list_width_leaves_room_for_both_sides_of_the_split() {
        let cases = [(500, 500.0), (600, 600.0), (2000, 600.0)];
        for (list, expected) in cases {
            let sidebar = layout(1280.0, list, Column::List).sidebar;
            assert_eq!((list, sidebar), (list, expected));
        }
    }

    #[test]
    fn the_columns_follow_the_window() {
        let cases = [
            ((1280.0, 360), (360.0, Some(432.0), Some(300.0))),
            ((1101.0, 360), (360.0, Some(370.5), Some(247.0))),
            ((1100.0, 360), (272.0, Some(414.0), None)),
            ((800.0, 360), (272.0, None, None)),
            ((900.0, 240), (240.0, None, None)),
        ];
        for ((width, list), (sidebar, diff, detail)) in cases {
            let expected = Layout {
                sidebar,
                diff,
                detail,
            };
            assert_eq!(layout(width, list, Column::List), expected, "{width}");
        }
    }

    #[test]
    fn the_split_shows_wherever_both_minimum_widths_fit_beside_the_sidebar() {
        let cases = [
            (952.0, false, Some(320.0)),
            (951.0, false, None),
            (800.0, true, Some(374.0)),
        ];
        for (width, collapsed, want) in cases {
            let column = if collapsed {
                Column::Rail
            } else {
                Column::List
            };
            let diff = layout(width, 360, column).diff;
            assert_eq!((width, collapsed, diff), (width, collapsed, want));
        }
    }

    #[test]
    fn a_dragged_split_keeps_both_minimum_widths() {
        let cases = [
            (500.0, 1000.0, Some(500.0)),
            (100.0, 1000.0, Some(320.0)),
            (900.0, 1000.0, Some(640.0)),
            (400.0, 680.0, Some(320.0)),
            (400.0, 679.0, None),
        ];
        for (dragged, main, want) in cases {
            let width = Split::dragged(dragged, main).diff_width(main);
            assert_eq!((dragged, main, width), (dragged, main, want));
        }
    }

    #[test]
    fn a_diff_alone_fills_the_split_beside_the_rail() {
        let sizes = layout(1600.0, 360, Column::List);
        let cases = [
            (Shows::Both, 1600.0, Some(432.0)),
            (Shows::Left, 1600.0, Some(432.0)),
            (Shows::Right, 1600.0, Some(1208.0)),
            (Shows::Right, 900.0, None),
        ];

        for (shows, width, diff) in cases {
            let split = Split {
                shows,
                ..Split::default()
            };

            assert_eq!(
                (shows, width, sizes.with_split(split, width).diff),
                (shows, width, diff)
            );
        }
    }

    #[test]
    fn a_tight_agent_column_leaves_its_buttons_to_the_diff() {
        let cases = [
            (1280.0, Shows::Both, false),
            (1280.0, Shows::Left, true),
            (1600.0, Shows::Both, true),
        ];

        for (width, shows, roomy) in cases {
            let split = Split {
                shows,
                ..Split::default()
            };
            let sizes = layout(width, 360, Column::List).with_split(split, width);

            assert_eq!(
                (width, shows, sizes.agent_roomy(shows, width)),
                (width, shows, roomy)
            );
        }
    }

    #[test]
    fn a_split_keeps_its_share_when_the_window_changes() {
        let split = Split::dragged(500.0, 1000.0);

        let widths = [1200.0, 800.0, 600.0].map(|main| split.diff_width(main));

        assert_eq!(widths, [Some(600.0), Some(400.0), None]);
    }

    #[test]
    fn the_review_panel_leaves_the_diff_its_minimum() {
        let cases = [
            (900.0, None),
            (920.0, Some(360.0)),
            (1240.0, Some(434.0)),
            (2400.0, Some(640.0)),
        ];

        for (area, want) in cases {
            assert_eq!(review_agent_width(area), want, "{area}");
        }
    }

    #[test]
    fn a_collapsed_list_takes_the_rail_width() {
        let sidebar = layout(1280.0, 360, Column::Rail).sidebar;
        assert!((sidebar - 52.0).abs() < f32::EPSILON, "{sidebar}");
    }
}
