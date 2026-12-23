//! Markdown to styled, wrapped lines.
//!
//! The subset a chat answer uses: headings, bullets, numbered items, quotes, fenced code, `code`, **bold** and
//! links. A line has colours but no weight, so bold shows as plain text and a heading in the accent colour. Text it
//! does not know stays as written, and an open fence or marker (the answer is still streaming) renders as far as
//! it goes, so a re-render of a growing text never fails.

use std::mem::take;

use ob_gui_api::Token;
use ob_gui_views::{Span, ViewLine};

/// A run of text in one colour.
struct Seg {
    text: String,
    token: Token,
}

impl Seg {
    fn new(text: impl Into<String>, token: Token) -> Self {
        Self {
            text: text.into(),
            token,
        }
    }
}

/// Renders `text` in lines of at most `width` characters where a word allows it.
pub(crate) fn render(text: &str, width: usize) -> Vec<ViewLine> {
    let mut out: Vec<ViewLine> = Vec::new();
    let mut fenced = false;
    for raw in text.lines() {
        if raw.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if fenced {
            out.push(ViewLine::plain(format!("  {raw}"), Token::InkBright));
        } else if raw.trim().is_empty() {
            if out.last().is_some_and(|last| !last.spans.is_empty()) {
                out.push(ViewLine::default());
            }
        } else {
            out.extend(line(raw.trim_end(), width));
        }
    }

    out
}

/// Wraps plain `text` (no markdown) in one colour behind a prefix.
pub(crate) fn plain(
    text: &str,
    first: (&str, Token),
    indent: &str,
    token: Token,
    width: usize,
) -> Vec<ViewLine> {
    wrap(&[Seg::new(text, token)], first, indent, width)
}

fn line(raw: &str, width: usize) -> Vec<ViewLine> {
    let muted = Token::InkMuted;
    if let Some(rest) = heading(raw) {
        return wrap(&[Seg::new(rest, Token::InkBright)], ("", muted), "", width);
    }
    if let Some(rest) = raw.trim_start().strip_prefix("> ") {
        let segs = inline(rest)
            .into_iter()
            .map(|seg| Seg::new(seg.text, Token::InkMuted))
            .collect::<Vec<_>>();
        return wrap(&segs, ("▎ ", muted), "▎ ", width);
    }
    let item = raw
        .trim_start()
        .strip_prefix("- ")
        .or_else(|| raw.trim_start().strip_prefix("* "));
    if let Some(rest) = item {
        return wrap(&inline(rest), ("• ", muted), "  ", width);
    }
    if let Some((number, rest)) = numbered(raw.trim_start()) {
        let pad = " ".repeat(number.chars().count());
        return wrap(&inline(rest), (&number, muted), &pad, width);
    }

    wrap(&inline(raw), ("", muted), "", width)
}

fn heading(raw: &str) -> Option<&str> {
    let rest = raw.trim_start_matches('#');
    let hashes = raw.chars().count().saturating_sub(rest.chars().count());

    (1..=6).contains(&hashes).then_some(())?;
    rest.strip_prefix(' ')
}

/// `1. text` as (`1. `, `text`).
fn numbered(raw: &str) -> Option<(String, &str)> {
    let rest = raw.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let digits = raw.len().saturating_sub(rest.len());
    let tail = rest.strip_prefix(". ")?;
    let number = raw.get(..digits)?;

    (!number.is_empty()).then(|| (format!("{number}. "), tail))
}

/// Where `pattern` first occurs in `chars` at or after `from`.
fn find(chars: &[char], from: usize, pattern: &[char]) -> Option<usize> {
    chars
        .windows(pattern.len().max(1))
        .enumerate()
        .skip(from)
        .find_map(|(at, window)| (window == pattern).then_some(at))
}

fn text_of(chars: &[char], from: usize, to: usize) -> String {
    chars
        .get(from..to)
        .map_or_default(|run| run.iter().collect())
}

/// The inline runs of one line: `code`, **bold** and \[links\](url) lose their markers; an unclosed marker stays.
fn inline(text: &str) -> Vec<Seg> {
    let chars: Vec<char> = text.chars().collect();
    let mut segs: Vec<Seg> = Vec::new();
    let mut plain = String::new();
    let mut at = 0;
    while let Some(&ch) = chars.get(at) {
        let rest = chars.get(at..).unwrap_or_default();
        let found =
            match ch {
                '`' => find(rest, 1, &['`'])
                    .map(|end| (Token::InkBright, 1, end, end.saturating_add(1))),
                '*' if rest.starts_with(&['*', '*']) => find(rest, 2, &['*', '*'])
                    .map(|end| (Token::Ink, 2, end, end.saturating_add(2))),
                '[' => link(rest),
                _plain => None,
            };
        if let Some((token, from, to, used)) = found {
            if !plain.is_empty() {
                segs.push(Seg::new(take(&mut plain), Token::Ink));
            }
            segs.push(Seg::new(text_of(rest, from, to), token));
            at = at.saturating_add(used);
        } else {
            plain.push(ch);
            at = at.saturating_add(1);
        }
    }
    if !plain.is_empty() {
        segs.push(Seg::new(plain, Token::Ink));
    }

    segs
}

/// `[label](url)` at the start of `rest`: the label, in the link colour.
fn link(rest: &[char]) -> Option<(Token, usize, usize, usize)> {
    let close = find(rest, 1, &[']', '('])?;
    let end = find(rest, close, &[')'])?;

    Some((Token::Focus, 1, close, end.saturating_add(1)))
}

/// Greedy word wrap into lines of `width`, behind `first` on the first line and `indent` on the rest.
struct Wrap {
    lines: Vec<ViewLine>,
    spans: Vec<Span>,
    run: String,
    run_token: Token,
    used: usize,
    indent: String,
    width: usize,
    fresh: bool,
}

impl Wrap {
    fn flush(&mut self) {
        if !self.run.is_empty() {
            self.spans
                .push(Span::new(take(&mut self.run), self.run_token));
        }
    }

    fn newline(&mut self) {
        self.flush();
        self.lines.push(ViewLine {
            spans: take(&mut self.spans),
            selected: false,
        });
        self.spans
            .push(Span::new(self.indent.as_str(), Token::InkMuted));
        self.used = self.indent.chars().count();
        self.fresh = true;
    }

    fn put(&mut self, ch: char, token: Token) {
        if self.used >= self.width {
            self.newline();
        }
        if token != self.run_token {
            self.flush();
            self.run_token = token;
        }
        self.run.push(ch);
        self.used = self.used.saturating_add(1);
    }
}

fn wrap(segs: &[Seg], first: (&str, Token), indent: &str, width: usize) -> Vec<ViewLine> {
    let room = indent.chars().count().max(first.0.chars().count());
    let mut state = Wrap {
        lines: Vec::new(),
        spans: vec![Span::new(first.0, first.1)],
        run: String::new(),
        run_token: Token::Ink,
        used: first.0.chars().count(),
        indent: indent.to_owned(),
        width: width.max(room.saturating_add(1)),
        fresh: true,
    };
    for chunk in chunks(segs) {
        let len: usize = chunk.iter().map(|(text, _)| text.chars().count()).sum();
        if !state.fresh {
            let fits = state.used.saturating_add(1).saturating_add(len) <= state.width;
            if fits || len > state.width.saturating_sub(state.indent.chars().count()) {
                state.put(' ', Token::Ink);
            } else {
                state.newline();
            }
        }
        for (text, token) in chunk {
            for ch in text.chars() {
                state.put(ch, token);
            }
        }
        state.fresh = false;
    }
    state.flush();
    state.lines.push(ViewLine {
        spans: take(&mut state.spans),
        selected: false,
    });

    state.lines
}

/// The words of `segs`: pieces with no space between them stay together, so a word is never split at a colour change.
fn chunks(segs: &[Seg]) -> Vec<Vec<(String, Token)>> {
    let mut out: Vec<Vec<(String, Token)>> = Vec::new();
    let mut word: Vec<(String, Token)> = Vec::new();
    for seg in segs {
        let mut piece = String::new();
        for ch in seg.text.chars() {
            if !ch.is_whitespace() {
                piece.push(ch);
                continue;
            }
            if !piece.is_empty() {
                word.push((take(&mut piece), seg.token));
            }
            if !word.is_empty() {
                out.push(take(&mut word));
            }
        }
        if !piece.is_empty() {
            word.push((piece, seg.token));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn texts(text: &str, width: usize) -> Vec<String> {
        render(text, width).iter().map(ViewLine::text).collect()
    }

    #[rstest]
    #[case::heading_paragraph_markers("# Title\n\nHello **world** and `x y`.", 80, &["Title", "", "Hello world and x y."])]
    #[case::bullets("- one\n* two words", 80, &["• one", "• two words"])]
    #[case::numbered("12. a", 80, &["12. a"])]
    #[case::fence_keeps_spacing("```rs\nlet a  = 1;\n```", 80, &["  let a  = 1;"])]
    #[case::open_fence_while_streaming("```\ncode", 80, &["  code"])]
    #[case::wrap_words("aaa bbb ccc", 7, &["aaa bbb", "ccc"])]
    #[case::wrap_hangs_under_the_bullet("- aaa bbb ccc", 8, &["• aaa", "  bbb", "  ccc"])]
    #[case::overlong_word_is_cut("abcdefgh", 3, &["abc", "def", "gh"])]
    #[case::link_keeps_its_label("[docs](http://x) now", 80, &["docs now"])]
    #[case::quote("> hi", 80, &["▎ hi"])]
    #[case::open_marker_stays("a **b", 80, &["a **b"])]
    #[case::blank_runs_collapse("a\n\n\n\nb", 80, &["a", "", "b"])]
    fn markdown_renders_to_lines(#[case] text: &str, #[case] width: usize, #[case] want: &[&str]) {
        assert_eq!(texts(text, width), want);
    }

    #[test]
    fn colours_mark_code_links_and_headings() {
        let lines = render("# H\n`c` [l](u) p", 80);
        let spans = |index: usize| -> Vec<(String, Token)> {
            lines.get(index).map_or_default(|line| {
                line.spans
                    .iter()
                    .map(|span| (span.text.clone(), span.token))
                    .collect()
            })
        };

        assert_eq!(
            spans(0).last().cloned(),
            Some(("H".to_owned(), Token::InkBright))
        );
        assert_eq!(
            spans(1),
            [
                (String::new(), Token::InkMuted),
                ("c".to_owned(), Token::InkBright),
                (" ".to_owned(), Token::Ink),
                ("l".to_owned(), Token::Focus),
                (" p".to_owned(), Token::Ink),
            ]
        );
    }
}
