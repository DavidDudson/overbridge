//! Type, size, radius, spacing and motion tokens of the Overbridge design system, in whole logical pixels.
//!
//! Renderers take these instead of literals. Colours are in [`crate::Theme`].

/// Which of the two bundled families a text style is set in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Interface text.
    Ui,
    /// Code, terminals and readouts: fixed width.
    Mono,
}

/// One step of the type scale. Ligatures are not part of it: they depend on the surface the text is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextStyle {
    /// The family.
    pub family: Family,
    /// Text size in pixels.
    pub size: u16,
    /// Line height in pixels.
    pub line_height: u16,
    /// OpenType weight, 400 to 600.
    pub weight: u16,
}

/// The type scale.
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
    /// Thread and card titles, headings in a transcript.
    pub const HEADING: TextStyle = style(Family::Ui, 16, 24, 600);
    /// Agent and user prose in a transcript.
    pub const READING: TextStyle = style(Family::Ui, 14, 22, 400);
    /// The default for every control, row and menu item.
    pub const LABEL: TextStyle = style(Family::Ui, 13, 20, 400);
    /// Selected tab, default button, pane title.
    pub const LABEL_STRONG: TextStyle = style(Family::Ui, 13, 20, 600);
    /// Metadata and hints: the smallest text in the app.
    pub const CAPTION: TextStyle = style(Family::Ui, 12, 16, 400);
    /// Diff, terminal and inline code.
    pub const CODE: TextStyle = style(Family::Mono, 13, 20, 400);
    /// Live numbers, branch names, paths and key hints.
    pub const READOUT: TextStyle = style(Family::Mono, 12, 16, 500);

    /// Every style with its name, in order.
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

/// A module of named values, with `ALL` listing them.
macro_rules! values {
    ($(#[$doc:meta])* $module:ident: $($(#[$item:meta])* $name:ident = $value:literal),+ $(,)?) => {
        $(#[$doc])*
        pub mod $module {
            $($(#[$item])* pub const $name: u16 = $value;)+

            /// Every value of the module with its name, in order.
            pub const ALL: &[(&str, u16)] = &[$((stringify!($name), $name)),+];
        }
    };
}

values! {
    /// Fixed dimensions of the chrome, in pixels.
    size:
    /// The side of an icon or status glyph.
    ICON = 16,
    /// A menu or list row.
    ROW = 28,
    /// How far a tree row sits in from its parent.
    TREE_INDENT = 18,
    /// A workspace card.
    CARD = 58,
    /// A card on one row.
    CARD_COMPACT = 36,
    /// A workspace card with a second block.
    CARD_TALL = 80,
    /// Between a workspace card's plate and its lines, and after the lines.
    CARD_GAP = 10,
    /// The priority mark on a workspace card.
    PRIORITY_ICON = 14,
    /// The width of a workspace's hover card.
    HOVER_CARD = 378,
    /// The label column of the hover card.
    HOVER_LABEL = 72,
    /// The width of one step of a lifecycle track.
    TRACK_STEP = 8,
    /// The side of the square state plate.
    STATE_PLATE = 28,
    /// A button or field.
    CONTROL = 28,
    /// The widest a transcript's prose and rows grow.
    READING = 720,
    /// A tool call row.
    TOOL_ROW = 24,
    /// The column of a tool call's verb.
    VERB_COLUMN = 48,
    PICKER = 160,
    /// A button's side padding.
    BUTTON_PAD = 10,
    /// The title bar.
    TITLE_BAR = 36,
    /// A pane header.
    PANE_HEADER = 32,
    /// The head of a foldable block of the sidebar.
    BLOCK_HEAD = 32,
    /// A folded block's badge for one state.
    BADGE = 20,
    /// The column of the loading and no-workspaces screens.
    VACANT = 560,
    /// One column of the shortcuts sheet.
    SHEET_COLUMN = 230,
    /// The sidebar as it opens.
    SIDEBAR = 304,
    /// The narrowest the sidebar drags to.
    SIDEBAR_MIN = 200,
    /// The widest the sidebar drags to.
    SIDEBAR_MAX = 400,
    /// The sidebar collapsed to a rail.
    RAIL = 52,
    /// The diff panel.
    DIFF_PANEL = 432,
    /// The height of a lifecycle track.
    TRACK = 5,
    /// The gap between the steps of a lifecycle track.
    TRACK_GAP = 1,
    /// The thickness of the active tab's underline.
    TAB_UNDERLINE = 3,
    /// The status bar, its top border included.
    STATUS_BAR = 25,
    /// The mark beside a repo in the status bar.
    STATUS_MARK = 8,
    /// The ring that shows how much of a usage limit is spent.
    USAGE_RING = 14,
    /// The app's drawing in the title bar.
    APP_ICON = 32,
    /// A window this wide or less is narrow: the work column is a tab and the turns column goes.
    NARROW = 1100,
    /// The most the sidebar takes of a narrow window.
    SIDEBAR_NARROW = 272,
    /// The turns column at its widest.
    TURNS = 420,
    /// The narrowest the window goes.
    WINDOW_MIN_WIDTH = 800,
    /// The shortest the window goes.
    WINDOW_MIN_HEIGHT = 500,
    /// A window narrower than this shows the rail in place of the sidebar.
    RAIL_BELOW = 800,
    /// The length of each arm of the keyboard bracket.
    BRACKET_ARM = 12,
    /// The thickness of the keyboard bracket.
    BRACKET_STROKE = 2,
    /// The height of the slash hatch strip.
    HATCH = 10,
    /// The width of a hatch stripe, measured across it.
    HATCH_STRIPE = 6,
    /// The gap between hatch stripes, measured across them.
    HATCH_GAP = 8,
    /// The width of a context gauge segment.
    GAUGE_SEGMENT_WIDTH = 6,
    /// The height of a context gauge segment.
    GAUGE_SEGMENT_HEIGHT = 8,
    FILTER_FIELD = 280,
}

values! {
    /// Corner radii: panes are cut square, only things you press are eased.
    radius:
    /// Panes, rows and cards.
    PANE = 0,
    /// Buttons and fields.
    CONTROL = 3,
    /// Popups and dialogs.
    POPUP = 4,
}

values! {
    /// Spacing steps to compose from.
    space:
    /// Gap between gauge segments, key-hint padding.
    S2 = 2,
    /// The seam between panes, icon to badge.
    S4 = 4,
    /// Icon to label inside a control or row.
    S6 = 6,
    /// Row and field side padding, gap between buttons.
    S8 = 8,
    /// Card and pane-header padding.
    S12 = 12,
    /// The fifth step.
    S16 = 16,
    /// The sixth step.
    S24 = 24,
    /// The widest step.
    S32 = 32,
}

values! {
    /// Times in milliseconds. A state change is drawn at once; the running glyph is the only thing that moves.
    motion:
    /// One turn of the running glyph.
    GLYPH_TURN_MS = 1600,
    /// How long a notice stays.
    NOTICE_MS = 8000,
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
                ("label", Family::Ui, 13, 20, 400),
                ("label-strong", Family::Ui, 13, 20, 600),
                ("caption", Family::Ui, 12, 16, 400),
                ("code", Family::Mono, 13, 20, 400),
                ("readout", Family::Mono, 12, 16, 500),
            ]
        );
    }
}
