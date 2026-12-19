//! The `test(...)` and `it(...)` calls of a file, and the assertions in them.

use std::ops::Range;

use super::mask::mask;
use super::patterns::Patterns;

/// How far past the opening parenthesis a test's quoted name is looked for, in UTF-16 units.
const NAME_LOOKAHEAD: usize = 40;

/// One test call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TestBlock {
    pub(super) name: String,
    pub(super) start_line: usize,
    pub(super) end_line: usize,
    /// The masked text of the whole call.
    pub(super) body: String,
}

/// The 1-based line of byte `offset`.
fn line_at(text: &str, offset: usize) -> usize {
    text.as_bytes()
        .iter()
        .take(offset)
        .filter(|byte| **byte == b'\n')
        .count()
        .saturating_add(1)
}

/// The offset just past the bracket that closes the one at `open`.
fn close_of(masked: &str, open: usize) -> Option<usize> {
    let mut depth = 0_usize;

    for (at, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'{' | b'[' => depth = depth.saturating_add(1),
            b')' | b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(at.saturating_add(1));
                }
            }
            _ => {}
        }
    }

    None
}

/// The first `NAME_LOOKAHEAD` UTF-16 units of `text`.
fn lookahead(text: &str) -> &str {
    let mut units = 0_usize;
    let end = text
        .char_indices()
        .find_map(|(at, ch)| {
            units = units.saturating_add(ch.len_utf16());
            (units > NAME_LOOKAHEAD).then_some(at)
        })
        .unwrap_or(text.len());

    text.get(..end).unwrap_or(text)
}

/// The quoted name after the call's parenthesis at `open`, or `(unnamed)`.
fn name_of(patterns: &Patterns, src: &str, open: usize) -> String {
    let rest = src.get(open..).unwrap_or_default();
    let name = patterns
        .quoted_name
        .find(lookahead(rest))
        .and_then(|found| found.group(1).map(|quote| (found.end(), quote)))
        .and_then(|(from, quote)| {
            let mark = rest.get(quote)?;
            let len = rest.get(from..)?.find(mark)?;

            (from.saturating_add(len) > 0).then(|| rest.get(from..from.saturating_add(len)))?
        });

    name.map_or_else(|| "(unnamed)".to_owned(), str::to_owned)
}

/// The end of a call: its closing bracket, and for `.each(table)(name, fn)` the one after the table.
fn call_end(patterns: &Patterns, masked: &str, call: &Range<usize>) -> Option<usize> {
    let end = close_of(masked, call.end)?;
    let each = masked
        .get(call.clone())
        .is_some_and(|text| text.contains(".each"));

    if !each {
        return Some(end);
    }
    let after = masked.get(end..).unwrap_or_default();

    patterns.call_open.find(after).map_or(Some(end), |next| {
        close_of(masked, end.saturating_add(next.end()).saturating_sub(1))
    })
}

/// The `test(...)` / `it(...)` calls of a file, with `.each(table)(name, fn)` read as one call.
#[must_use]
pub(super) fn test_blocks(patterns: &Patterns, src: &str) -> Vec<TestBlock> {
    let masked = mask(src);

    patterns
        .test_call
        .find_iter(&masked)
        .filter_map(|found| {
            let range = found.range();
            let end = call_end(patterns, &masked, &range)?;

            Some(TestBlock {
                name: name_of(patterns, src, range.end),
                start_line: line_at(&masked, range.start),
                end_line: line_at(&masked, end),
                body: masked.get(range.start..end)?.to_owned(),
            })
        })
        .collect()
}

/// Assertions in a test body: `expect.assertions(0)` and `expect.hasAssertions` set up a check but are not one.
#[must_use]
pub(super) fn count_assertions(patterns: &Patterns, body: &str) -> usize {
    let mut stripped = String::with_capacity(body.len());
    let mut kept = 0_usize;

    for found in patterns.setup_only.find_iter(body) {
        stripped.push_str(body.get(kept..found.start()).unwrap_or_default());
        kept = found.end();
    }
    stripped.push_str(body.get(kept..).unwrap_or_default());

    Patterns::count(&patterns.assertion, &stripped)
}
