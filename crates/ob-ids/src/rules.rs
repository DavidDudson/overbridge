//! What each kind of identifier accepts. Pure functions from text to the same text or an error.

use crate::IdError;

const NAME_MAX: usize = 100;
const BRANCH_MAX: usize = 255;
const SESSION_MAX: usize = 128;

fn bounded(kind: &'static str, s: &str, max: usize) -> Result<(), IdError> {
    if s.is_empty() {
        Err(IdError::Empty { kind })
    } else if s.len() > max {
        Err(IdError::TooLong { kind, max })
    } else {
        Ok(())
    }
}

fn first_bad(kind: &'static str, s: &str, ok: impl Fn(char) -> bool) -> Result<(), IdError> {
    s.chars()
        .find(|c| !ok(*c))
        .map_or(Ok(()), |ch| Err(IdError::BadChar { kind, ch }))
}

/// A workspace or repo name: letters and digits first, then letters, digits, `.`, `_` or `-`.
pub(crate) fn name(kind: &'static str, s: String) -> Result<String, IdError> {
    bounded(kind, &s, NAME_MAX)?;
    if !s.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return Err(IdError::Rejected {
            kind,
            value: s,
            why: "must start with a letter or digit",
        });
    }
    first_bad(kind, &s, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
    })?;
    Ok(s)
}

/// A session id: letters, digits, `_` and `-`.
pub(crate) fn session(kind: &'static str, s: String) -> Result<String, IdError> {
    bounded(kind, &s, SESSION_MAX)?;
    first_bad(kind, &s, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
    })?;
    Ok(s)
}

/// A branch name by the rules of `git check-ref-format --branch` that matter to us.
pub(crate) fn branch(kind: &'static str, s: String) -> Result<String, IdError> {
    bounded(kind, &s, BRANCH_MAX)?;
    first_bad(kind, &s, |c| {
        !c.is_control() && !c.is_whitespace() && !"~^:?*[\\".contains(c)
    })?;
    let why = if s == "@" {
        Some("a lone @ is reserved")
    } else if s.contains("..") || s.contains("@{") || s.contains("//") {
        Some("contains '..', '@{' or '//'")
    } else if s.starts_with(['-', '/']) || s.ends_with(['/', '.']) {
        Some("starts with '-' or '/', or ends with '/' or '.'")
    } else if s
        .split('/')
        .any(|p| p.starts_with('.') || p.strip_suffix(".lock").is_some())
    {
        Some("a component starts with '.' or ends with '.lock'")
    } else {
        None
    };
    match why {
        Some(why) => Err(IdError::Rejected {
            kind,
            value: s,
            why,
        }),
        None => Ok(s),
    }
}

/// A GitHub issue or PR number: one or more.
pub(crate) fn number(kind: &'static str, n: u64) -> Result<u64, IdError> {
    if n == 0 {
        Err(IdError::Zero { kind })
    } else {
        Ok(n)
    }
}
