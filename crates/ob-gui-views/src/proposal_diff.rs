use ob_diffview::{Span as Words, token_spans};
use ob_gui_api::{Colour, Highlight, Token};

use crate::lines::{Mark, Span, ViewLine};

/// `diff_lines` with the unchanged lines of each hunk in `path`'s syntax colours; a changed line keeps its tone.
pub(crate) fn coloured_lines(diff: &str, path: &str, syntax: &dyn Highlight) -> Vec<ViewLine> {
    let mut out = diff_lines(diff);
    let lines = shown(diff);
    let mut at = 0_usize;
    for hunk in lines.split(|line| line.starts_with("@@")) {
        let (rows, side): (Vec<usize>, Vec<&str>) = hunk
            .iter()
            .enumerate()
            .filter(|(_, line)| line.starts_with(' ') || line.starts_with('+'))
            .filter_map(|(row, line)| Some((at.saturating_add(row), line.get(1..)?)))
            .unzip();
        for ((row, text), colours) in rows.iter().zip(&side).zip(syntax.highlight(path, &side)) {
            if starts(&lines, *row, " ")
                && !colours.is_empty()
                && let Some(line) = out.get_mut(*row)
            {
                line.spans = coloured(text, &colours);
            }
        }
        at = at.saturating_add(hunk.len()).saturating_add(1);
    }
    out
}

fn coloured(text: &str, colours: &[Colour]) -> Vec<Span> {
    let plain = |from: usize, to: usize| Some((from..to, Token::Ink));
    let mut done = 0_usize;
    let mut runs: Vec<_> = vec![Span::new(" ", Token::Ink)];
    let pieces = colours.iter().flat_map(|colour| {
        let before = plain(done, colour.range.start);
        done = colour.range.end;
        [before, Some((colour.range.clone(), colour.token))]
    });
    let cut: Vec<_> = pieces.flatten().collect();
    runs.extend(
        cut.into_iter()
            .chain(plain(done, text.len()))
            .filter_map(|(range, token)| {
                let piece = text.get(range).filter(|piece| !piece.is_empty())?;
                Some(Span::new(piece, token))
            }),
    );
    runs
}

fn shown(diff: &str) -> Vec<String> {
    diff.lines()
        .map(|line| {
            line.replace('\t', "    ")
                .replace(|ch: char| ch.is_control(), "")
        })
        .collect()
}

pub(crate) fn diff_lines(diff: &str) -> Vec<ViewLine> {
    let lines = shown(diff);
    let headers = headers(&lines);
    let mut out: Vec<ViewLine> = lines
        .iter()
        .zip(&headers)
        .map(|(line, header)| whole(line, *header))
        .collect();
    let changed =
        |at: usize, sign: &str| headers.get(at) == Some(&false) && starts(&lines, at, sign);
    let mut index = 0_usize;

    while index < lines.len() {
        let end = run_end(index, |at| changed(at, "-"));
        let stop = run_end(end, |at| changed(at, "+"));
        for (old_at, new_at) in (index..end).zip(end..stop) {
            mark_pair(&mut out, &lines, old_at, new_at);
        }
        index = stop.max(index.saturating_add(1));
    }

    out
}

fn run_end(mut at: usize, holds: impl Fn(usize) -> bool) -> usize {
    while holds(at) {
        at = at.saturating_add(1);
    }
    at
}

fn starts(lines: &[String], index: usize, lead: &str) -> bool {
    lines.get(index).is_some_and(|line| line.starts_with(lead))
}

/// File header lines, which only come before a file's first hunk: past it, `--- x` removes `-- x`.
fn headers(lines: &[String]) -> Vec<bool> {
    lines
        .iter()
        .scan(false, |inside, line| {
            *inside = !line.starts_with("diff --git") && (*inside || line.starts_with("@@"));
            Some(!*inside && is_header(line))
        })
        .collect()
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

fn whole(line: &str, header: bool) -> ViewLine {
    let (token, mark) = if line.starts_with("@@") {
        (Token::InkBright, None)
    } else if header {
        (Token::InkMuted, None)
    } else if line.starts_with('+') {
        (Token::InkBright, Some(Mark::Added))
    } else if line.starts_with('-') {
        (Token::InkBright, Some(Mark::Removed))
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
    token: Token::InkBright,
    rest: Some(Mark::Removed),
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

    /// Colours each `let` as a keyword.
    #[derive(Debug)]
    struct Lets;

    impl Highlight for Lets {
        fn highlight(&self, _path: &str, lines: &[&str]) -> Vec<Vec<Colour>> {
            lines
                .iter()
                .map(|line| {
                    line.match_indices("let")
                        .map(|(at, word)| Colour {
                            range: at..at.saturating_add(word.len()),
                            token: Token::SyntaxKeyword,
                        })
                        .collect()
                })
                .collect()
        }
    }

    #[test]
    fn only_unchanged_lines_take_syntax_colours_and_keep_their_text() {
        let diff = "@@ -1 +1 @@\n let a;\n+let b;\n@@ -5 +5 @@\n x; let c;";

        let lines = coloured_lines(diff, "a.rs", &Lets);
        let keywords: Vec<usize> = lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .filter(|span| span.token == Token::SyntaxKeyword)
                    .count()
            })
            .collect();

        assert_eq!(
            (
                keywords,
                lines.iter().map(ViewLine::text).collect::<Vec<_>>()
            ),
            (
                vec![0, 1, 0, 0, 1],
                diff.lines().map(str::to_owned).collect::<Vec<_>>()
            )
        );
    }

    #[test]
    fn a_dashed_line_inside_a_hunk_is_a_change_not_a_file_header() {
        let diff = "--- a/q.sql\n+++ b/q.sql\n@@ -1 +1 @@\n--- old note\n+++ new note";

        let marks: Vec<Option<Mark>> = diff_lines(diff)
            .iter()
            .map(|line| line.spans.first().and_then(|span| span.mark))
            .collect();

        assert_eq!(
            marks,
            [None, None, None, Some(Mark::Removed), Some(Mark::Added)]
        );
    }

    #[test]
    fn a_tab_keeps_its_indent() {
        let lines: Vec<String> = diff_lines("+\tx").iter().map(ViewLine::text).collect();

        assert_eq!(lines, ["+    x"]);
    }
}
