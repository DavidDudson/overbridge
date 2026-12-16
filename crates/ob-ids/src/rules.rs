//! What each kind of identifier accepts. Pure functions from text to the same text or an error.

use crate::IdError;

const NAME_MAX: usize = 100;
const BRANCH_MAX: usize = 255;
const SESSION_MAX: usize = 128;

const fn bounded(kind: &'static str, text: &str, max: usize) -> Result<(), IdError> {
    if text.is_empty() {
        Err(IdError::Empty { kind })
    } else if text.len() > max {
        Err(IdError::TooLong { kind, max })
    } else {
        Ok(())
    }
}

fn first_bad(kind: &'static str, text: &str, ok: impl Fn(char) -> bool) -> Result<(), IdError> {
    text.chars()
        .find(|candidate| !ok(*candidate))
        .map_or(Ok(()), |ch| Err(IdError::BadChar { kind, ch }))
}

/// A workspace or repo name: letters and digits first, then letters, digits, `.`, `_` or `-`.
pub(crate) fn name(kind: &'static str, text: String) -> Result<String, IdError> {
    bounded(kind, &text, NAME_MAX)?;
    if !text.starts_with(|ch: char| ch.is_ascii_alphanumeric()) {
        return Err(IdError::Rejected {
            kind,
            value: text,
            why: "must start with a letter or digit",
        });
    }
    first_bad(kind, &text, |ch| {
        ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-')
    })?;
    Ok(text)
}

/// A session id: letters, digits, `_` and `-`.
pub(crate) fn session(kind: &'static str, text: String) -> Result<String, IdError> {
    bounded(kind, &text, SESSION_MAX)?;
    first_bad(kind, &text, |ch| {
        ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')
    })?;
    Ok(text)
}

/// A branch name by the rules of `git check-ref-format --branch` that matter to us.
pub(crate) fn branch(kind: &'static str, text: String) -> Result<String, IdError> {
    bounded(kind, &text, BRANCH_MAX)?;
    first_bad(kind, &text, |ch| {
        !ch.is_control() && !ch.is_whitespace() && !"~^:?*[\\".contains(ch)
    })?;
    let why = if text == "@" {
        Some("a lone @ is reserved")
    } else if text.contains("..") || text.contains("@{") || text.contains("//") {
        Some("contains '..', '@{' or '//'")
    } else if text.starts_with(['-', '/']) || text.ends_with(['/', '.']) {
        Some("starts with '-' or '/', or ends with '/' or '.'")
    } else if text
        .split('/')
        .any(|part| part.starts_with('.') || part.strip_suffix(".lock").is_some())
    {
        Some("a component starts with '.' or ends with '.lock'")
    } else {
        None
    };
    match why {
        Some(why) => Err(IdError::Rejected {
            kind,
            value: text,
            why,
        }),
        None => Ok(text),
    }
}

/// A GitHub issue or PR number: one or more.
pub(crate) const fn number(kind: &'static str, value: u64) -> Result<u64, IdError> {
    if value == 0 {
        Err(IdError::Zero { kind })
    } else {
        Ok(value)
    }
}
