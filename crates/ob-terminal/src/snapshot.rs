//! What a renderer draws: styled runs of cells per row, plus the cursor.

use crate::selection::{Highlight, Scrollback};

/// A colour as the terminal named it; the renderer maps it through its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// The theme's text colour.
    Foreground,
    /// The theme's background colour.
    Background,
    /// One of the 256 palette entries; 0 to 15 are the ANSI colours.
    Indexed(u8),
    /// A 24 bit colour.
    Rgb {
        /// Red channel.
        red: u8,
        /// Green channel.
        green: u8,
        /// Blue channel.
        blue: u8,
    },
}

/// Weight and brightness of text. A cell that is both bold and dim draws as normal, as the other emulators do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intensity {
    /// Regular text.
    Normal,
    /// Bold text.
    Bold,
    /// Dimmed text.
    Dim,
}

/// How a run of cells looks, with reverse video already applied (the two colours are swapped).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// Text colour.
    pub foreground: Paint,
    /// Cell background.
    pub background: Paint,
    /// Weight and brightness.
    pub intensity: Intensity,
    /// Italic slant.
    pub italic: bool,
    /// Any kind of underline.
    pub underline: bool,
    /// Struck through.
    pub strikethrough: bool,
}

impl Style {
    /// The style of untouched cells.
    pub const PLAIN: Self = Self {
        foreground: Paint::Foreground,
        background: Paint::Background,
        intensity: Intensity::Normal,
        italic: false,
        underline: false,
        strikethrough: false,
    };

    /// Whether blank cells in this style paint nothing.
    #[must_use]
    pub fn is_invisible_blank(&self) -> bool {
        self.background == Paint::Background && !self.underline && !self.strikethrough
    }
}

/// Consecutive cells of one row in one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Column of the first cell.
    pub column: usize,
    /// Width in cells: a wide character counts two.
    pub width: usize,
    /// The characters, with their combining marks.
    pub text: String,
    /// How to draw them.
    pub style: Style,
}

/// The cursor's look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    /// A filled cell.
    Block,
    /// A line under the cell.
    Underline,
    /// A vertical bar before the cell.
    Beam,
    /// The outline of a cell.
    HollowBlock,
}

/// A visible cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    /// Row in the viewport.
    pub row: usize,
    /// Column in the viewport.
    pub column: usize,
    /// How to draw it.
    pub shape: CursorShape,
}

/// The visible grid at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Width in cells.
    pub columns: usize,
    /// Height in rows.
    pub rows: usize,
    /// One entry per row: the runs that paint something, left to right.
    pub lines: Vec<Vec<Run>>,
    /// The cursor, or none when it is hidden or scrolled out of view.
    pub cursor: Option<Cursor>,
    /// The selected cells, one entry per row that has any.
    pub selection: Vec<Highlight>,
    /// Where the viewport sits in the history.
    pub scrollback: Scrollback,
}
