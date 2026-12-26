use crate::links::Link;
use crate::selection::{Highlight, Scrollback};

/// The renderer maps it through its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    Foreground,
    Background,
    /// 0 to 15 are the ANSI colours.
    Indexed(u8),
    Rgb {
        red: u8,
        green: u8,
        blue: u8,
    },
}

/// A cell that is both bold and dim draws as normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intensity {
    Normal,
    Bold,
    Dim,
}

/// Reverse video is already applied (the two colours are swapped).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub foreground: Paint,
    pub background: Paint,
    pub intensity: Intensity,
    pub italic: bool,
    /// Any kind of underline.
    pub underline: bool,
    pub strikethrough: bool,
}

impl Style {
    pub const PLAIN: Self = Self {
        foreground: Paint::Foreground,
        background: Paint::Background,
        intensity: Intensity::Normal,
        italic: false,
        underline: false,
        strikethrough: false,
    };

    #[must_use]
    pub fn is_invisible_blank(&self) -> bool {
        self.background == Paint::Background && !self.underline && !self.strikethrough
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub column: usize,
    /// In cells: a wide character counts two.
    pub width: usize,
    /// With combining marks.
    pub text: String,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Underline,
    Beam,
    HollowBlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub column: usize,
    pub shape: CursorShape,
    /// A beam always blinks; another shape only if the program asked for it.
    pub blinking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub columns: usize,
    pub rows: usize,
    /// Per row, the runs that paint something, left to right.
    pub lines: Vec<Vec<Run>>,
    /// None when hidden or scrolled out of view.
    pub cursor: Option<Cursor>,
    /// One entry per row that has any.
    pub selection: Vec<Highlight>,
    pub links: Vec<Link>,
    pub scrollback: Scrollback,
}
