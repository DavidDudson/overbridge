//! What a data pane hands the shell to draw: styled lines of text, free of any toolkit.

use ob_gui_api::Token;

/// A run of text in one theme colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Silenced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// The text, without control characters.
    pub text: String,
    /// The theme slot that colours it; the shell asks the theme for the real colour.
    pub token: Token,
    pub mark: Option<Mark>,
}

impl Span {
    /// A span of `text` in `token`.
    #[must_use]
    pub fn new(text: impl Into<String>, token: Token) -> Self {
        let text: String = text.into();

        Self {
            text: text.chars().filter(|ch| !ch.is_control()).collect(),
            token,
            mark: None,
        }
    }

    #[must_use]
    pub const fn mark(mark: Mark, token: Token) -> Self {
        Self {
            text: String::new(),
            token,
            mark: Some(mark),
        }
    }
}

/// One line of a pane.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewLine {
    /// Its runs, left to right.
    pub spans: Vec<Span>,
    /// Whether the cursor is on it.
    pub selected: bool,
}

impl ViewLine {
    /// A line of one span.
    #[must_use]
    pub fn plain(text: impl Into<String>, token: Token) -> Self {
        Self {
            spans: vec![Span::new(text, token)],
            selected: false,
        }
    }

    /// The line's text without its colours.
    #[must_use]
    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

/// The cursor after a step of `delta` rows over `len` rows, kept inside them.
pub(crate) fn step(cursor: usize, delta: isize, len: usize) -> usize {
    let last = len.saturating_sub(1);

    cursor.saturating_add_signed(delta).min(last)
}

/// A line telling that the newest read failed, above the last good model.
pub(crate) fn error_line(error: &str) -> ViewLine {
    let flat: String = error.chars().filter(|ch| !ch.is_control()).collect();

    ViewLine::plain(format!("! {flat}"), Token::StatusFailed)
}
