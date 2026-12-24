//! Colour and weight sequences.

const ESC: char = '\u{1b}';
const RESET: &str = "\u{1b}[0m";

/// The colours the panes draw in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Red,
    Green,
    Yellow,
    Blue,
    Purple,
    Cyan,
    Grey,
}

impl Color {
    /// The colour named `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "red" => Some(Self::Red),
            "green" => Some(Self::Green),
            "yellow" => Some(Self::Yellow),
            "blue" => Some(Self::Blue),
            "purple" => Some(Self::Purple),
            "cyan" => Some(Self::Cyan),
            "grey" => Some(Self::Grey),
            _ => None,
        }
    }

    /// The SGR parameters of the colour.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Red => "31",
            Self::Green => "32",
            Self::Yellow => "33",
            Self::Blue => "34",
            Self::Purple => "35",
            Self::Cyan => "36",
            Self::Grey => "38;5;245",
        }
    }
}

/// `text` in `color`, then a reset.
#[must_use]
pub fn colorize(text: &str, color: Color) -> String {
    format!("{ESC}[{}m{text}{RESET}", color.code())
}

#[must_use]
pub fn inverse(text: &str) -> String {
    format!("{ESC}[7m{text}{RESET}")
}

#[must_use]
pub fn dim(text: &str) -> String {
    format!("{ESC}[2m{text}{RESET}")
}

#[must_use]
pub fn bold(text: &str) -> String {
    format!("{ESC}[1m{text}{RESET}")
}
