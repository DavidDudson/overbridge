//! Design tokens in whole logical pixels; renderers take these, not literals.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Ui,
    Mono,
}

/// Ligatures depend on the surface, so they are not part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextStyle {
    pub family: Family,
    pub size: u16,
    pub line_height: u16,
    /// OpenType weight, 400 to 600.
    pub weight: u16,
}

pub mod text {
    use super::{Family, TextStyle};

    const fn style(family: Family, size: u16, line_height: u16, weight: u16) -> TextStyle {
        TextStyle {
            family,
            size,
            line_height,
            weight,
        }
    }

    /// One per window or dialog.
    pub const TITLE: TextStyle = style(Family::Ui, 20, 28, 600);
    /// Thread and card titles, transcript headings.
    pub const HEADING: TextStyle = style(Family::Ui, 16, 24, 600);
    /// Transcript prose.
    pub const READING: TextStyle = style(Family::Ui, 14, 22, 400);
    /// Default for controls, rows and menu items.
    pub const LABEL: TextStyle = style(Family::Ui, 14, 20, 400);
    /// Selected tab, default button, pane title.
    pub const LABEL_STRONG: TextStyle = style(Family::Ui, 14, 20, 600);
    /// Metadata and hints: the smallest text.
    pub const CAPTION: TextStyle = style(Family::Ui, 12, 16, 400);
    /// Diff, terminal and inline code.
    pub const CODE: TextStyle = style(Family::Mono, 16, 24, 400);
    /// Live numbers, branch names, paths and key hints.
    pub const READOUT: TextStyle = style(Family::Mono, 12, 16, 500);

    pub const ALL: [(&str, TextStyle); 8] = [
        ("title", TITLE),
        ("heading", HEADING),
        ("reading", READING),
        ("label", LABEL),
        ("label-strong", LABEL_STRONG),
        ("caption", CAPTION),
        ("code", CODE),
        ("readout", READOUT),
    ];
}

macro_rules! values {
    ($(#[$doc:meta])* $module:ident: $($(#[$item:meta])* $name:ident = $value:literal),+ $(,)?) => {
        $(#[$doc])*
        pub mod $module {
            $($(#[$item])* pub const $name: u16 = $value;)+

            pub const ALL: &[(&str, u16)] = &[$((stringify!($name), $name)),+];
        }
    };
}

values! {
    /// Pixels.
    size:
    ICON = 16,
    /// A local check's icon, at the size to use; the others fit a heading, a dense row and the smallest one.
    CHECK_ICON = 18,
    CHECK_ICON_LARGE = 24,
    CHECK_ICON_SMALL = 16,
    CHECK_ICON_SMALLEST = 14,
    /// Sixteen result dots, so a table's columns line up.
    HISTORY = 192,
    ROW = 28,
    /// Per tree level.
    TREE_INDENT = 18,
    /// The least a full workspace card stands; its title wraps past it.
    CARD = 64,
    CARD_COMPACT = 36,
    /// A Kanban column.
    KANBAN_COLUMN = 240,
    /// Between a workspace card's plate and its lines, and after the lines.
    CARD_GAP = 12,
    /// The least width of a workspace card's plate and ticket column; a long id widens it.
    CARD_LEAD = 52,
    PRIORITY_ICON = 14,
    HOVER_CARD = 378,
    INDICATOR_POPOVER = 432,
    INDICATOR_POPOVER_HEIGHT = 480,
    CHECKS_POPOVER = 720,
    CHECKS_CELL = 112,
    CHECKS_NAME = 140,
    CHECKS_NAME_MIN = 48,
    HEADER_TITLE_MIN = 48,
    HOVER_LABEL = 72,
    TRACK_STEP = 8,
    /// One step of the card's step meter.
    STEP_SEGMENT = 4,
    /// The shape that says a listed step's state.
    STEP_MARK = 10,
    /// A listed step's name, ahead of its detail.
    STEP_NAME = 168,
    /// An armada's item table: the number, the state, the workspace, the PR and the retry button.
    ITEM_NUMBER = 56,
    ITEM_STATE = 80,
    ITEM_WORKSPACE = 96,
    ITEM_PR = 48,
    ITEM_RETRY = 72,
    /// The item table's Focus button.
    ITEM_FOCUS = 80,
    /// The pane's step list, past which it scrolls.
    STEP_LIST = 220,
    STATE_PLATE = 28,
    CONTROL = 32,
    CONTROL_BAR = 28,
    /// Widest transcript prose and rows.
    READING = 720,
    TOOL_ROW = 24,
    DRAWER_PAD = 12,
    MIN_TERMINAL = 120,
    VERB_COLUMN = 48,
    PICKER = 160,
    SHORT_PICKER = 104,
    BUTTON_PAD = 16,
    TITLE_BAR = 44,
    PANE_HEADER = 40,
    BLOCK_HEAD = 32,
    BADGE = 20,
    /// The height of a progress bar.
    BAR = 4,
    /// The least width of a count badge, wide enough for `99+`.
    COUNT = 24,
    VACANT = 560,
    /// The tallest an inline screenshot is drawn.
    SHOT = 320,
    SHEET_COLUMN = 230,
    SIDEBAR = 304,
    SIDEBAR_MIN = 200,
    SIDEBAR_MAX = 400,
    RAIL = 52,
    DIFF_PANEL = 432,
    /// The least width of each side of the main split.
    SPLIT_AGENT_MIN = 360,
    SPLIT_DIFF_MIN = 320,
    /// What the review diff keeps beside its Claude panel.
    REVIEW_DIFF_MIN = 560,
    /// The width of the area that drags the split's divider.
    SPLIT_HANDLE = 6,
        SPLIT_RAIL = 32,
        SPLIT_AGENT_ROOMY = 640,
    DETAIL_PANEL = 300,
    TRACK = 5,
    TRACK_GAP = 1,
    TAB_UNDERLINE = 3,
    /// Top border included.
    STATUS_BAR = 29,
    STATUS_MARK = 8,
    /// Shows how much of a usage limit is spent.
    USAGE_RING = 14,
    APP_ICON = 32,
    /// At this width or less the work column is a tab.
    NARROW = 1100,
    /// Sidebar maximum in a narrow window.
    SIDEBAR_NARROW = 272,
    WINDOW_MIN_WIDTH = 800,
    WINDOW_MIN_HEIGHT = 500,
    /// Below this width the rail replaces the sidebar.
    RAIL_BELOW = 800,
    BRACKET_ARM = 12,
    BRACKET_STROKE = 2,
    HATCH = 10,
    /// Measured across the stripe.
    HATCH_STRIPE = 6,
    /// Measured across the stripes.
    HATCH_GAP = 8,
    GAUGE_SEGMENT_WIDTH = 6,
    GAUGE_SEGMENT_HEIGHT = 8,
    FILTER_FIELD = 280,
    PERF_NAV = 200,
    PERF_GRAPH = 140,
    /// The agent header's usage popover and each graph in it.
    USAGE_PANEL = 360,
    USAGE_GRAPH = 48,
    TABLE_NUMBER = 96,
    TABLE_RESOURCE = 116,
    TABLE_TEXT = 144,
    CHECK_GRAPH = 96,
    CHECK_ROW = 36,
    CHECK_ACTIONS = 320,
}

values! {
    /// Panes are square; only pressable things are eased.
    radius:
    PANE = 0,
    CONTROL = 3,
    POPUP = 4,
}

values! {
    space:
    /// Gap between gauge segments, key-hint padding.
    S2 = 2,
    /// Seam between panes, icon to badge.
    S4 = 4,
    /// Icon to label.
    S6 = 6,
    /// Row and field side padding, button gap.
    S8 = 8,
    /// Card and pane-header padding.
    S12 = 12,
    S16 = 16,
    S24 = 24,
    S32 = 32,
}

values! {
    /// Milliseconds. A state change draws at once; only the glyphs of a machine at work, the bell's flash and a milestone announcement move.
    motion:
    /// One frame of a moving state glyph: four a second.
    GLYPH_FRAME_MS = 250,
    /// How long a milestone announcement says what happened, then which item.
    NEWS_WHAT_MS = 1500,
    NEWS_WHICH_MS = 2500,
    /// The announcement widening or narrowing.
    NEWS_SLIDE_MS = 200,
    /// How long a terminal's "Copied" hint stays.
    COPIED_MS = 1500,
    /// Half a period of the bell's flash.
    BELL_BLINK_MS = 200,
    /// The pointer rests this long before a popover opens, as long as GPUI's tooltip delay.
    POPOVER_OPEN_MS = 500,
    /// How long a left popover waits for the pointer to reach it.
    POPOVER_CLOSE_MS = 150,
    /// Between two frames of the screensaver, the one thing in the window that moves by itself.
    SCREENSAVER_FRAME_MS = 33,
}

pub mod graph {
    pub const NODE_W: f32 = 244.0;
    pub const NODE_H: f32 = 138.0;
    /// A card's padding, head and title, and one fact row under them.
    const CARD_HEAD: f32 = 64.0;
    const CARD_ROW: f32 = 19.0;

    /// A node tall enough for `rows` facts, never shorter than [`NODE_H`].
    #[must_use]
    pub fn node_height(rows: usize) -> f32 {
        let rows = u16::try_from(rows).map_or_else(|_| f32::from(u16::MAX), f32::from);

        CARD_ROW.mul_add(rows, CARD_HEAD).max(NODE_H)
    }

    pub const EPIC_NODE_W: f32 = 330.0;
    pub const EPIC_NODE_H: f32 = 176.0;
    pub const BAR_W: f32 = 8.0;
    pub const BAR_H: f32 = 5.0;
    pub const FRAME_HEAD: f32 = 36.0;
    pub const GAP_X: f32 = 72.0;
    pub const GAP_Y: f32 = 26.0;
    pub const MARGIN: f32 = 28.0;
    pub const ZOOM_MIN: f32 = 0.25;
    pub const ZOOM_MAX: f32 = 2.0;
    pub const ZOOM_STEP: f32 = 1.2;
    pub const DRAG_SLOP: f32 = 3.0;
    pub const DASH: f32 = 5.0;
    pub const STROKE: f32 = 1.5;
    pub const RADIUS: f32 = 4.0;
    pub const PAD: f32 = 8.0;
    pub const FADED: f32 = 0.5;
    pub const WHEEL_LINE: f32 = 20.0;
}

pub mod perf_graph {
    pub const STROKE: f32 = 1.5;
    pub const DOT: f32 = 4.0;
    pub const DASH: f32 = 5.0;
}

pub mod settings {
    pub const NAV: f32 = 236.0;
    pub const PAGE_MAX: f32 = 820.0;
    pub const PAGE_MIN: f32 = 400.0;
    pub const SIDE: f32 = 280.0;
    pub const BAR: f32 = 48.0;
    pub const NUMBER_FIELD: f32 = 112.0;
    pub const REPO_ACTION: f32 = 120.0;
    /// The column of an Agents row's name and reset.
    pub const ROLE: f32 = 112.0;
}

pub mod welcome {
    pub const PAGE_MAX: f32 = 920.0;
}

pub mod running {
    pub const APP_MIN: f32 = 120.0;
    pub const SAID_MAX: f32 = 120.0;
    pub const PORT: f32 = 64.0;
    pub const OWNER: f32 = 140.0;
    pub const STARTED: f32 = 72.0;
    pub const STARTED_AT: f32 = 96.0;
    pub const CPU: f32 = 68.0;
    pub const MEMORY: f32 = 92.0;
    pub const UP: f32 = 56.0;
    pub const STATUS: f32 = 150.0;
    pub const PROBLEM: f32 = 220.0;
    pub const ACTIONS: f32 = 180.0;
    pub const PANEL: f32 = 380.0;
    pub const PANEL_BELOW: f32 = 280.0;
    pub const FACT: f32 = 72.0;
    pub const TABLE_MIN: f32 = 784.0;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_type_scale_is_the_design_systems() {
        let scale = text::ALL.map(|(name, style)| {
            (
                name,
                style.family,
                style.size,
                style.line_height,
                style.weight,
            )
        });
        assert_eq!(
            scale,
            [
                ("title", Family::Ui, 20, 28, 600),
                ("heading", Family::Ui, 16, 24, 600),
                ("reading", Family::Ui, 14, 22, 400),
                ("label", Family::Ui, 14, 20, 400),
                ("label-strong", Family::Ui, 14, 20, 600),
                ("caption", Family::Ui, 12, 16, 400),
                ("code", Family::Mono, 16, 24, 400),
                ("readout", Family::Mono, 12, 16, 500),
            ]
        );
    }
}
