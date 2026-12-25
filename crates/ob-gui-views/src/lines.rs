//! Styled text lines a data pane hands the shell, free of any toolkit.

use ob_gui_api::Token;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Silenced,
    Added,
    AddedWord,
    RemovedWord,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Without control characters.
    pub text: String,
    /// The shell resolves it against the theme.
    pub token: Token,
    pub mark: Option<Mark>,
}

impl Span {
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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewLine {
    pub spans: Vec<Span>,
    /// The cursor is on it.
    pub selected: bool,
}

impl ViewLine {
    #[must_use]
    pub fn plain(text: impl Into<String>, token: Token) -> Self {
        Self {
            spans: vec![Span::new(text, token)],
            selected: false,
        }
    }

    #[must_use]
    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

/// Stays inside `len` rows.
pub(crate) fn step(cursor: usize, delta: isize, len: usize) -> usize {
    let last = len.saturating_sub(1);

    cursor.saturating_add_signed(delta).min(last)
}

/// Shown above the last good model.
pub(crate) fn error_line(error: &str) -> ViewLine {
    let flat: String = error.chars().filter(|ch| !ch.is_control()).collect();

    ViewLine::plain(format!("! {flat}"), Token::StatusFailed)
}
