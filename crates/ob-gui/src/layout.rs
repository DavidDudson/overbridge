use ob_gui_api::metrics::{running, size};
use serde::{Deserialize, Serialize};

use crate::sides::Side;

/// At most.
const TOP_SHARE: f32 = 0.45;

/// Logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub(crate) sidebar: f32,
    pub(crate) top: f32,
    pub(crate) diff: Option<f32>,
    pub(crate) panel: f32,
    /// The side panel while it shows a whole file.
    pub(crate) wide: f32,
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

/// What the right drawer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RightPanel {
    Requests,
    Proposals,
}

/// The right drawer. No `size` is the default width.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Right {
    size: Option<f32>,
    pub(crate) shows: Option<RightPanel>,
}

impl Right {
    /// The drawer after its divider is dragged to `width` in an `area` it shares with the pane.
    pub(crate) fn dragged(self, width: f32, area: f32) -> Self {
        Self {
            size: right_within(width, area).or(self.size),
            ..self
        }
    }

    pub(crate) const fn showing(self, shows: Option<RightPanel>) -> Self {
        Self { shows, ..self }
    }

    pub(crate) const fn reset(self) -> Self {
        Self { size: None, ..self }
    }

    /// A whole file is never drawn narrower than its own default.
    pub(crate) fn width(self, default: f32, area: f32, whole: bool) -> f32 {
        self.size
            .and_then(|size| right_within(size, area))
            .map_or(
                default,
                |width| {
                    if whole { width.max(default) } else { width }
                },
            )
    }
}

fn right_within(width: f32, area: f32) -> Option<f32> {
    let least = f32::from(size::RIGHT_DRAWER_MIN);
    let most = area - f32::from(size::SPLIT_AGENT_MIN);

    (most >= least).then(|| width.clamp(least, most))
}

/// The left or bottom drawer. No `size` is the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Edge {
    pub(crate) size: Option<f32>,
    pub(crate) open: bool,
}

impl Edge {
    pub(crate) const fn bottom() -> Self {
        Self {
            size: None,
            open: true,
        }
    }

    /// The drawer after its divider is dragged to `size`, leaving `keep` of `area` to the pane.
    pub(crate) fn dragged(self, size: f32, least: u16, area: f32, keep: u16) -> Self {
        match fit(size, f32::from(least), area - f32::from(keep), false) {
            Fit::Beside(size) => Self {
                size: Some(size),
                ..self
            },
            Fit::Over | Fit::Hidden => self,
        }
    }

    pub(crate) const fn reset(self) -> Self {
        Self { size: None, ..self }
    }

    pub(crate) const fn opened(self, open: bool) -> Self {
        Self { open, ..self }
    }
}

/// Where an open drawer goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Fit {
    /// Beside the pane, at this size.
    Beside(f32),
    /// No room beside it: the drawer takes the pane's place while it has the keyboard.
    Over,
    Hidden,
}

/// `most` is what the drawer can take with the pane still at its minimum.
pub(crate) fn fit(want: f32, least: f32, most: f32, focused: bool) -> Fit {
    match (most >= least, focused) {
        (true, _) => Fit::Beside(want.clamp(least, most)),
        (false, true) => Fit::Over,
        (false, false) => Fit::Hidden,
    }
}

impl Fit {
    pub(crate) const fn beside(self) -> f32 {
        match self {
            Self::Beside(size) => size,
            Self::Over | Self::Hidden => 0.0,
        }
    }
}

fn within(diff: f32, main: f32) -> Option<f32> {
    let least = f32::from(size::SPLIT_DIFF_MIN);
    let most = main - f32::from(size::SPLIT_AGENT_MIN);

    (most >= least).then(|| diff.clamp(least, most))
}

pub(crate) fn diff_files(width: f32) -> f32 {
    DIFF_FILES.min(width * 0.35)
}

pub(crate) fn review_list(width: f32, sidebar: f32) -> Option<f32> {
    (width > f32::from(size::NARROW))
        .then(|| f32::from(size::REVIEW_LIST).min((width - sidebar) * 0.4))
}

/// The turns' one-line summary with the drawer shut.
pub(crate) fn summary_height() -> f32 {
    f32::from(size::DRAWER_PAD).mul_add(2.0, f32::from(size::TOOL_ROW)) + 1.0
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
    /// The screen has nothing to list.
    Gone,
}

/// The configured list width and top pane height are upper limits.
pub(crate) fn layout(
    width: f32,
    height: f32,
    list_width: u16,
    top_height: u16,
    column: Column,
) -> Layout {
    let narrow = width <= f32::from(size::NARROW);
    let sidebar = match column {
        Column::Gone => 0.0,
        Column::Rail => f32::from(size::RAIL),
        Column::List if narrow => f32::from(list_width.min(size::SIDEBAR_NARROW)),
        Column::List => {
            let split = f32::from(size::SPLIT_AGENT_MIN + size::SPLIT_DIFF_MIN);
            f32::from(list_width).min(width - split)
        }
    };

    Layout {
        sidebar,
        top: f32::from(top_height).min(height * TOP_SHARE),
        diff: Split::default().diff_width(width - sidebar),
        panel: f32::from(size::DIFF_PANEL).min((width - sidebar) / 2.0),
        wide: f32::from(size::DIFF_PANEL * 2).min((width - sidebar) * 2.0 / 3.0),
        detail: (!narrow).then(|| f32::from(size::DETAIL_PANEL).min((width - sidebar) / 3.0)),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_app_panel_sits_beside_the_table_only_when_both_fit() {
        assert_eq!(running_panel(1280.0, 260.0), PanelPlace::Beside);
        assert_eq!(running_panel(1279.0, 260.0), PanelPlace::Below);
    }

    #[test]
    fn the_review_diff_sits_beside_the_list_only_in_a_wide_window() {
        assert_eq!(review_list(1100.0, 52.0), None);
        assert!(review_list(1101.0, 52.0).is_some());
    }

    #[test]
    fn the_review_list_takes_a_share_of_the_room_beside_the_sidebar_up_to_its_width() {
        let cases = [
            (1252.0, 52.0, 480.0),
            (1400.0, 400.0, 400.0),
            (2000.0, 52.0, 560.0),
        ];
        for (width, sidebar, expected) in cases {
            let list = review_list(width, sidebar);
            assert_eq!((width, sidebar, list), (width, sidebar, Some(expected)));
        }
    }

    #[test]
    fn a_wide_list_width_leaves_room_for_both_sides_of_the_split() {
        let cases = [(500, 500.0), (600, 600.0), (2000, 600.0)];
        for (list, expected) in cases {
            let sidebar = layout(1280.0, 800.0, list, 300, Column::List).sidebar;
            assert_eq!((list, sidebar), (list, expected));
        }
    }

    #[test]
    fn the_columns_follow_the_window() {
        let cases = [
            (
                (1280.0, 720.0, 360, 300),
                (360.0, 300.0, Some(432.0), 432.0, 613.3333, Some(300.0)),
            ),
            (
                (1101.0, 800.0, 360, 300),
                (360.0, 300.0, Some(370.5), 370.5, 494.0, Some(247.0)),
            ),
            (
                (1100.0, 800.0, 360, 300),
                (272.0, 300.0, Some(414.0), 414.0, 552.0, None),
            ),
            (
                (800.0, 500.0, 360, 300),
                (272.0, 225.0, None, 264.0, 352.0, None),
            ),
            (
                (900.0, 800.0, 240, 200),
                (240.0, 200.0, None, 330.0, 440.0, None),
            ),
        ];
        for ((width, height, list, top), (sidebar, height_of_top, diff, panel, wide, detail)) in
            cases
        {
            let expected = Layout {
                panel,
                wide,
                detail,
                sidebar,
                top: height_of_top,
                diff,
            };
            assert_eq!(
                layout(width, height, list, top, Column::List),
                expected,
                "{width}x{height}"
            );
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
            let diff = layout(width, 800.0, 360, 300, column).diff;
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
        let sizes = layout(1600.0, 900.0, 360, 300, Column::List);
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
            let sizes = layout(width, 900.0, 360, 300, Column::List).with_split(split, width);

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
    fn a_dragged_drawer_keeps_its_minimum_and_the_panes() {
        let cases = [
            (500.0, 1000.0, false, 500.0),
            (100.0, 1000.0, false, 320.0),
            (900.0, 1000.0, false, 640.0),
            (500.0, 679.0, false, 432.0),
            (400.0, 1000.0, true, 432.0),
        ];
        for (dragged, area, whole, want) in cases {
            let width = Right::default()
                .dragged(dragged, area)
                .width(432.0, area, whole);
            assert_eq!((dragged, area, width), (dragged, area, want));
        }
        let reset = Right::default().dragged(500.0, 1000.0).reset();
        assert!((reset.width(432.0, 1000.0, false) - 432.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_drawer_that_cannot_fit_takes_the_pane_only_with_the_keyboard() {
        let cases = [
            (300.0, 600.0, false, Fit::Beside(300.0)),
            (700.0, 600.0, false, Fit::Beside(600.0)),
            (100.0, 600.0, false, Fit::Beside(240.0)),
            (300.0, 239.0, true, Fit::Over),
            (300.0, 239.0, false, Fit::Hidden),
        ];
        for (want, most, focused, fitted) in cases {
            assert_eq!((most, fit(want, 240.0, most, focused)), (most, fitted));
        }
    }

    #[test]
    fn a_collapsed_list_takes_the_rail_width() {
        let sidebar = layout(1280.0, 800.0, 360, 300, Column::Rail).sidebar;
        assert!((sidebar - 52.0).abs() < f32::EPSILON, "{sidebar}");
    }
}
