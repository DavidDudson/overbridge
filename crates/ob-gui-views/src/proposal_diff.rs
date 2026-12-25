use ob_diffview::{Span as Words, token_spans};
use ob_gui_api::Token;

use crate::lines::{Mark, Span, ViewLine};

pub(crate) fn diff_lines(diff: &str) -> Vec<ViewLine> {
    let lines: Vec<String> = diff
        .lines()
        .map(|line| line.replace('\t', "    "))
        .collect();
    let mut out: Vec<ViewLine> = lines.iter().map(|line| whole(line)).collect();
    let mut index = 0_usize;

    while index < lines.len() {
        let end = run_end(&lines, index, is_removed);
        let stop = run_end(&lines, end, is_added);
        for (old_at, new_at) in (index..end).zip(end..stop) {
            mark_pair(&mut out, &lines, old_at, new_at);
        }
        index = stop.max(index.saturating_add(1));
    }

    out
}

fn run_end(lines: &[String], mut at: usize, holds: fn(&[String], usize) -> bool) -> usize {
    while at < lines.len() && holds(lines, at) {
        at = at.saturating_add(1);
    }
    at
}

fn starts(lines: &[String], index: usize, lead: &str) -> bool {
    lines.get(index).is_some_and(|line| line.starts_with(lead))
}

fn is_removed(lines: &[String], index: usize) -> bool {
    starts(lines, index, "-")
        && !(starts(lines, index, "--- ") && starts(lines, index.saturating_add(1), "+++ "))
}

fn is_added(lines: &[String], index: usize) -> bool {
    starts(lines, index, "+")
        && !(starts(lines, index, "+++ ")
            && index
                .checked_sub(1)
                .is_some_and(|before| starts(lines, before, "--- ")))
}

fn is_header(line: &str) -> bool {
    [
        "diff --git",
        "index ",
        "--- ",
        "+++ ",
        "new file",
        "deleted file",
    ]
    .iter()
    .any(|lead| line.starts_with(lead))
}

fn whole(line: &str) -> ViewLine {
    let (token, mark) = if line.starts_with("@@") {
        (Token::InkBright, None)
    } else if is_header(line) {
        (Token::InkMuted, None)
    } else if line.starts_with('+') {
        (Token::InkBright, Some(Mark::Added))
    } else if line.starts_with('-') {
        (Token::InkMuted, None)
    } else {
        (Token::Ink, None)
    };
    let mut span = Span::new(line, token);
    span.mark = mark;

    ViewLine {
        spans: vec![span],
        selected: false,
    }
}

fn reads_as_edit(old: &str, new: &str, spans: &[Words]) -> bool {
    let size = |text: &str| text.chars().filter(|ch| !ch.is_whitespace()).count();
    let shared: usize = spans
        .iter()
        .filter(|span| !span.changed)
        .filter_map(|span| old.get(span.start..span.end))
        .map(size)
        .sum();

    shared > 0 && shared.saturating_mul(5) >= size(old).max(size(new)).saturating_mul(2)
}

fn mark_pair(out: &mut [ViewLine], lines: &[String], old_at: usize, new_at: usize) {
    let (Some(old), Some(new)) = (
        lines.get(old_at).and_then(|line| line.get(1..)),
        lines.get(new_at).and_then(|line| line.get(1..)),
    ) else {
        return;
    };
    let (left, right) = token_spans(old, new);
    if !reads_as_edit(old, new, &left) {
        return;
    }
    if let Some(slot) = out.get_mut(old_at) {
        slot.spans = marked(&REMOVED, old, &left);
    }
    if let Some(slot) = out.get_mut(new_at) {
        slot.spans = marked(&ADDED, new, &right);
    }
}

struct Side {
    sign: &'static str,
    token: Token,
    rest: Option<Mark>,
    word: Mark,
}

const REMOVED: Side = Side {
    sign: "-",
    token: Token::InkMuted,
    rest: None,
    word: Mark::RemovedWord,
};

const ADDED: Side = Side {
    sign: "+",
    token: Token::InkBright,
    rest: Some(Mark::Added),
    word: Mark::AddedWord,
};

fn marked(side: &Side, text: &str, spans: &[Words]) -> Vec<Span> {
    let mut lead = Span::new(side.sign, side.token);
    lead.mark = side.rest;
    let mut out = vec![lead];
    out.extend(spans.iter().filter_map(|words| {
        let text = text.get(words.start..words.end)?;
        let (token, mark) = if words.changed {
            (Token::InkBright, Some(side.word))
        } else {
            (side.token, side.rest)
        };
        let mut span = Span::new(text, token);
        span.mark = mark;
        Some(span)
    }));

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn words(diff: &str, mark: Mark) -> Vec<String> {
        diff_lines(diff)
            .into_iter()
            .flat_map(|line| line.spans)
            .filter(|span| span.mark == Some(mark))
            .map(|span| span.text)
            .collect()
    }

    #[rstest]
    #[case::an_edit("-turn it on\n+turn it off", &["on"], &["off"])]
    #[case::another_line("-alpha beta gamma\n+one two three", &[], &[])]
    #[case::file_headers("--- a/x.md\n+++ b/x.md", &[], &[])]
    #[case::inside_punctuation("-call(one)\n+call(two)", &["one"], &["two"])]
    #[case::second_of_two("-one a\n-two b\n+one a\n+two c", &["b"], &["c"])]
    fn only_the_changed_words_of_a_replaced_line_are_marked(
        #[case] diff: &str,
        #[case] removed: &[&str],
        #[case] added: &[&str],
    ) {
        assert_eq!(words(diff, Mark::RemovedWord), removed);
        assert_eq!(words(diff, Mark::AddedWord), added);
    }

    #[test]
    fn a_tab_keeps_its_indent() {
        let lines: Vec<String> = diff_lines("+\tx").iter().map(ViewLine::text).collect();

        assert_eq!(lines, ["+    x"]);
    }
}
