//! The one line that stands for a bot's comment: `summaryOf` in `src/findings.ts`.

use crate::js;

const BADGES: [&str; 9] = [
    "potential issue",
    "refactor suggestion",
    "nitpick",
    "trivial",
    "critical",
    "major",
    "minor",
    "verification",
    "\u{26a0}\u{fe0f}",
];

/// The text without its HTML comments (`<!-- ... -->`); an unclosed one stays.
fn without_comments(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;

    while let Some(start) = rest.find("<!--") {
        let (before, from) = rest.split_at(start);

        match from.get(4..).and_then(|inner| inner.find("-->")) {
            Some(end) => {
                out.push_str(before);
                rest = from.get(end.saturating_add(7)..).unwrap_or_default();
            }
            None => break,
        }
    }
    out.push_str(rest);

    out
}

/// `line.replace(/\*\*|__/g, "")`.
fn without_emphasis(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;

    while let Some(ch) = rest.chars().next() {
        if rest.starts_with("**") || rest.starts_with("__") {
            rest = rest.get(2..).unwrap_or_default();
        } else {
            out.push(ch);
            rest = rest.get(ch.len_utf8()..).unwrap_or_default();
        }
    }

    out
}

/// A line that opens with a badge such as `_⚠️ Potential issue_ | _🟠 Major_`, once the marks before its first word are dropped.
fn is_badge(line: &str) -> bool {
    let lead =
        line.trim_start_matches(|ch: char| matches!(ch, '_' | '*' | '|') || js::is_space(ch));
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let after_marks = lead.trim_start_matches(|ch: char| !word(ch) && !js::is_space(ch));
    let marks = lead.len().saturating_sub(after_marks.len());
    let bare = if marks > 0 {
        lead.get(marks..)
            .unwrap_or_default()
            .trim_start_matches(js::is_space)
    } else {
        lead
    };
    let lowered = bare.to_ascii_lowercase();

    BADGES.iter().any(|badge| lowered.starts_with(badge))
}

fn opens_a_block(line: &str) -> bool {
    ["```", "<details", "<summary", "</"]
        .iter()
        .any(|open| line.starts_with(open))
}

/// The first line of a bot comment that says something, cut to 200 units.
pub(crate) fn summary_of(body: &str) -> String {
    let clean = without_comments(body);

    for raw in clean.split('\n') {
        let line = without_emphasis(raw);
        let line = js::trim(&line);

        if line.is_empty() || (is_badge(line) && js::utf16_len(line) < 80) || opens_a_block(line) {
            continue;
        }
        let kept = line.trim_matches(|ch: char| matches!(ch, '_' | '*') || js::is_space(ch));

        return js::utf16_prefix(&js::one_line(kept), 200).to_owned();
    }

    js::utf16_prefix(&js::one_line(&clean), 200).to_owned()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_first_line_that_says_something() {
        let table = [
            (
                "_\u{26a0}\u{fe0f} Potential issue_ | _\u{1f7e0} Major_\n\n**Guard the null path.**\n\nDetails.",
                "Guard the null path.",
            ),
            (
                "<!-- hidden -->\nPlain first line\nsecond",
                "Plain first line",
            ),
            ("<details>\n<summary>x</summary>\nthe point", "the point"),
            ("<!-- open", "<!-- open"),
            ("   ", ""),
            (
                "Major bug found here that is long enough to not be a badge at all, so it stays as the summary",
                "Major bug found here that is long enough to not be a badge at all, so it stays as the summary",
            ),
        ];

        for (given, want) in table {
            assert_eq!(summary_of(given), want, "{given:?}");
        }
    }
}
