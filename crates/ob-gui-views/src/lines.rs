//! Styled text lines a data pane hands the shell, free of any toolkit.

use ob_gui_api::Token;

use crate::check_icon::CheckIcon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Silenced,
    Added,
    Removed,
    AddedWord,
    RemovedWord,
    /// The icon of a local check, in the span's token.
    Check(CheckIcon),
    /// A failure: the window lists it in its error log and leaves its line empty.
    Fault,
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
    /// Reads `! message`.
    #[must_use]
    pub fn fault(message: &str) -> Self {
        Self {
            spans: vec![Span {
                mark: Some(Mark::Fault),
                ..Span::new(format!("! {message}"), Token::StatusFailed)
            }],
            selected: false,
        }
    }

    /// The message of a line made by [`ViewLine::fault`].
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
        self.spans
            .iter()
            .any(|span| span.mark == Some(Mark::Fault))
            .then(|| self.spans.first())
            .flatten()
            .and_then(|span| span.text.strip_prefix("! "))
    }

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

/// How far `g` and `G` move: [`step`] stops at the ends.
pub(crate) fn jump(name: &str) -> Option<isize> {
    match name {
        "g" => Some(isize::MIN),
        "G" => Some(isize::MAX),
        _other => None,
    }
}

/// Above the last good model.
pub(crate) fn error_line(error: &str) -> ViewLine {
    let flat: String = error.chars().filter(|ch| !ch.is_control()).collect();

    ViewLine::fault(&flat)
}
