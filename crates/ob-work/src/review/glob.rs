//! The globs of a persona's guard, as `Bun.Glob` matches them (`src/persona-guard.ts`): `*`, `?`, `[set]`, `{a,b}` and `**`. A leading dot is no special case.
//! A pattern with other syntax (a leading `!`, a backslash, an extglob group) does not compile, so the caller leaves the command to TypeScript.

use std::iter::Peekable;
use std::str::Chars;

use regress::Regex;

/// A compiled glob.
pub(super) struct Glob(Regex);

impl Glob {
    /// None for a pattern this port does not read as Bun does.
    pub(super) fn new(pattern: &str) -> Option<Self> {
        if pattern.starts_with('!') || pattern.contains(['\\', '(', ')']) {
            return None;
        }
        let body = translate(pattern)?;

        Regex::new(&format!("^(?:{body})$")).ok().map(Self)
    }

    pub(super) fn matches(&self, path: &str) -> bool {
        self.0.find(path).is_some()
    }
}

/// The regular expression of `pattern`, one path segment at a time.
fn translate(pattern: &str) -> Option<String> {
    let parts = split_top(pattern, '/');
    let last = parts.len().saturating_sub(1);
    let mut out = String::new();

    for (at, part) in parts.iter().enumerate() {
        if *part == "**" {
            out.push_str(if at == last {
                ".*"
            } else if at == 0 {
                "(?:[^/]+/)*"
            } else {
                "(?:[^/]*/)*"
            });
            continue;
        }
        out.push_str(&segment(part)?);

        if at != last {
            out.push('/');
        }
    }

    Some(out)
}

/// `text` cut at each `sep` that is not inside braces.
fn split_top(text: &str, sep: char) -> Vec<&str> {
    let mut depth = 0_usize;
    let mut parts = Vec::new();
    let mut from = 0;

    for (at, found) in text.char_indices() {
        if found == '{' {
            depth = depth.saturating_add(1);
        } else if found == '}' {
            depth = depth.saturating_sub(1);
        } else if found == sep && depth == 0 {
            parts.push(text.get(from..at).unwrap_or_default());
            from = at.saturating_add(sep.len_utf8());
        }
    }
    parts.push(text.get(from..).unwrap_or_default());

    parts
}

/// One path segment (it may hold braces, whose alternatives may hold slashes).
fn segment(part: &str) -> Option<String> {
    if part == "*" {
        return Some("[^/]+".to_owned());
    }
    let mut chars = part.chars().peekable();
    let mut out = String::new();

    while let Some(found) = chars.next() {
        match found {
            '*' => {
                while chars.next_if_eq(&'*').is_some() {}
                out.push_str("[^/]*");
            }
            '?' => out.push_str("[^/]"),
            '[' => out.push_str(&class(&mut chars)?),
            '{' => out.push_str(&alternatives(&mut chars)?),
            other => {
                if !(other.is_ascii_alphanumeric() || other == '_' || !other.is_ascii()) {
                    out.push('\\');
                }
                out.push(other);
            }
        }
    }

    Some(out)
}

/// The `[set]` after its `[`.
fn class(chars: &mut Peekable<Chars<'_>>) -> Option<String> {
    let mut inner = String::new();
    let mut closed = false;

    for found in chars.by_ref() {
        if found == ']' {
            closed = true;
            break;
        }
        inner.push(found);
    }
    let set = inner
        .strip_prefix('!')
        .map_or_else(|| inner.clone(), |rest| format!("^{rest}"));

    closed.then(|| format!("[{set}]"))
}

/// The `{a,b}` group after its `{`, as a non-capturing alternation.
fn alternatives(chars: &mut Peekable<Chars<'_>>) -> Option<String> {
    let mut depth = 1_usize;
    let mut inner = String::new();

    for found in chars.by_ref() {
        if found == '{' {
            depth = depth.saturating_add(1);
        } else if found == '}' {
            depth = depth.saturating_sub(1);
        }

        if depth == 0 {
            let options: Option<Vec<String>> = split_top(&inner, ',')
                .iter()
                .map(|option| translate(option))
                .collect();

            return options.map(|found_options| format!("(?:{})", found_options.join("|")));
        }
        inner.push(found);
    }

    None
}
