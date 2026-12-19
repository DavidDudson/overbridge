//! The row under the limits: a prompt, a busy note, an error or a note (`Footer`, `footerRow` of `src/sidebar.ts`, `src/prompt.ts`).

use ob_termtext::{Color, colorize, dim, fit, fit_tail, text_width};
use serde::Deserialize;

/// The key hint after a prompt that has room for it.
const PROMPT_HINT: &str = "⏎ go  esc cancel";
/// The cursor and its padding after the typed text.
const CURSOR: &str = "█";
const HINT_GAP: usize = 2;

/// A one-line text prompt: what is typed, and what asked for it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct Prompt {
    pub text: String,
    /// Set once the new-workspace prompt got an id alone and asks which repo it belongs to.
    #[serde(default)]
    pub id: Option<String>,
    /// The key whose binding asked for the text.
    #[serde(default)]
    pub binding: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub row: Option<String>,
}

/// What a busy footer says is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BusyVerb {
    #[default]
    Starting,
    Freezing,
    Running,
}

impl BusyVerb {
    const fn word(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Freezing => "freezing",
            Self::Running => "running",
        }
    }
}

/// What the row under the limits shows; idle shows no row.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Footer {
    #[default]
    Idle,
    Prompt {
        prompt: Prompt,
    },
    Busy {
        id: String,
        #[serde(default)]
        verb: Option<BusyVerb>,
    },
    Error {
        message: String,
    },
    Note {
        message: String,
    },
}

fn prompt_label(prompt: &Prompt) -> String {
    match (&prompt.binding, &prompt.id) {
        (Some(binding), _) => format!("{}: ", prompt.label.as_ref().unwrap_or(binding)),
        (None, None) => "new ws: ".to_owned(),
        (None, Some(id)) => format!("repo for {id}: "),
    }
}

/// The prompt row `typed` with a dim key hint after it when both fit in `inner` columns.
fn prompt_with_hint(typed: &str, inner: usize) -> Option<String> {
    let used = text_width(typed).saturating_add(HINT_GAP);
    let hint = text_width(PROMPT_HINT);

    (used.saturating_add(hint) <= inner).then(|| {
        format!(
            "{}{}{}",
            fit(typed, used),
            dim(PROMPT_HINT),
            " ".repeat(inner.saturating_sub(used).saturating_sub(hint))
        )
    })
}

/// A footer that is not idle as one row `inner` columns wide.
fn footer_row(footer: &Footer, inner: usize) -> Option<String> {
    match footer {
        Footer::Idle => None,
        Footer::Prompt { prompt } => {
            let typed = format!("{}{}{CURSOR}", prompt_label(prompt), prompt.text);

            Some(prompt_with_hint(&typed, inner).unwrap_or_else(|| fit_tail(&typed, inner)))
        }
        Footer::Busy { id, verb } => Some(dim(&fit(
            &format!("{} {id}…", verb.unwrap_or_default().word()),
            inner,
        ))),
        Footer::Error { message } => Some(colorize(&fit(message, inner), Color::Red)),
        Footer::Note { message } => Some(dim(&fit(message, inner))),
    }
}

/// The footer's rows: none when idle, else its one row.
#[must_use]
pub fn footer_rows(footer: &Footer, inner: usize) -> Vec<String> {
    footer_row(footer, inner).into_iter().collect()
}
