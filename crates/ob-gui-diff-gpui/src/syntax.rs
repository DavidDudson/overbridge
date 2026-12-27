//! A side is parsed as the whole file where its text is known, else one hunk at a time, which may misread a construct
//! that opens above the hunk.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use ob_diff::{FileDiff, Grammar, LineKind, MAX_WHOLE_BYTES};
use ob_diffview::HunkId;
use ob_gui_api::{Colour, Highlight, Token};
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

/// Capture names the grammar queries are matched against, each with its colour slot.
const CLASSES: [(&str, Token); 13] = [
    ("keyword", Token::SyntaxKeyword),
    ("string", Token::SyntaxString),
    ("escape", Token::SyntaxString),
    ("number", Token::SyntaxNumber),
    ("boolean", Token::SyntaxConstant),
    ("comment", Token::SyntaxComment),
    ("function", Token::SyntaxFunction),
    ("type", Token::SyntaxType),
    ("constant", Token::SyntaxConstant),
    ("attribute", Token::SyntaxAttribute),
    ("text.title", Token::SyntaxKeyword),
    ("text.literal", Token::SyntaxString),
    ("text.uri", Token::SyntaxString),
];

/// The grammar's own query leaves out an inline node's punctuation children, which breaks every span they delimit.
const MARKDOWN_INLINE: &str = r#"((inline) @injection.content
  (#set! injection.language "markdown_inline")
  (#set! injection.include-children))"#;

/// The grammar and queries of one language; `None` for the inline half of Markdown.
struct Spec {
    language: tree_sitter::Language,
    highlights: String,
    injections: &'static str,
}

fn spec(grammar: Option<Grammar>) -> Spec {
    let plain = |language: tree_sitter::Language, highlights: &str| Spec {
        language,
        highlights: highlights.to_owned(),
        injections: "",
    };
    // A TypeScript query adds to the JavaScript one; the later pattern of a node wins.
    let typed = |language: tree_sitter::Language, jsx: &str| Spec {
        language,
        highlights: [
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            jsx,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ]
        .join("\n"),
        injections: "",
    };
    let Some(grammar) = grammar else {
        return plain(
            tree_sitter_md::INLINE_LANGUAGE.into(),
            tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
        );
    };
    match grammar {
        Grammar::Rust => plain(
            tree_sitter_rust::LANGUAGE.into(),
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        ),
        Grammar::TypeScript => typed(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), ""),
        Grammar::Tsx => typed(
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        ),
        Grammar::JavaScript => plain(
            tree_sitter_javascript::LANGUAGE.into(),
            &[
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            ]
            .join("\n"),
        ),
        Grammar::Json => plain(
            tree_sitter_json::LANGUAGE.into(),
            tree_sitter_json::HIGHLIGHTS_QUERY,
        ),
        Grammar::Toml => plain(
            tree_sitter_toml_ng::LANGUAGE.into(),
            tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
        ),
        Grammar::Yaml => plain(
            tree_sitter_yaml::LANGUAGE.into(),
            tree_sitter_yaml::HIGHLIGHTS_QUERY,
        ),
        Grammar::Markdown => Spec {
            language: tree_sitter_md::LANGUAGE.into(),
            highlights: tree_sitter_md::HIGHLIGHT_QUERY_BLOCK.to_owned(),
            injections: MARKDOWN_INLINE,
        },
        Grammar::Shell => plain(
            tree_sitter_bash::LANGUAGE.into(),
            tree_sitter_bash::HIGHLIGHT_QUERY,
        ),
        Grammar::Nix => plain(
            tree_sitter_nix::LANGUAGE.into(),
            tree_sitter_nix::HIGHLIGHTS_QUERY,
        ),
    }
}

fn config(grammar: Option<Grammar>) -> Option<HighlightConfiguration> {
    let spec = spec(grammar);
    let mut config =
        HighlightConfiguration::new(spec.language, "diff", &spec.highlights, spec.injections, "")
            .ok()?;
    let names: Vec<&str> = CLASSES.iter().map(|(name, _)| *name).collect();
    config.configure(&names);
    Some(config)
}

/// Each built at its first use and shared by every pane: compiling a query takes milliseconds, which a frame that opens
/// a new pane cannot spend again.
struct Configs {
    by_grammar: [OnceLock<Option<HighlightConfiguration>>; Grammar::ALL.len()],
    inline: OnceLock<Option<HighlightConfiguration>>,
}

static CONFIGS: Configs = Configs {
    by_grammar: [const { OnceLock::new() }; Grammar::ALL.len()],
    inline: OnceLock::new(),
};

impl Configs {
    fn get(&self, grammar: Grammar) -> Option<&HighlightConfiguration> {
        let at = Grammar::ALL.iter().position(|known| *known == grammar)?;
        self.by_grammar
            .get(at)?
            .get_or_init(|| config(Some(grammar)))
            .as_ref()
    }

    fn inline(&self) -> Option<&HighlightConfiguration> {
        self.inline.get_or_init(|| config(None)).as_ref()
    }
}

struct Engine {
    highlighter: Highlighter,
    max_bytes: usize,
}

impl Engine {
    fn new(max_bytes: usize) -> Self {
        Self {
            highlighter: Highlighter::new(),
            max_bytes,
        }
    }

    /// The colours of each line, read as one text; all empty when the language is unknown or the text too big.
    fn lines(&mut self, path: &str, lines: &[&str]) -> Vec<Vec<Colour>> {
        let mut found: Vec<Vec<Colour>> = vec![Vec::new(); lines.len()];
        let size: usize = lines.iter().map(|line| line.len().saturating_add(1)).sum();
        let Some(grammar) = Grammar::for_path(path).filter(|_| size <= self.max_bytes) else {
            return found;
        };
        let Some(config) = CONFIGS.get(grammar) else {
            return found;
        };
        let mut text = String::with_capacity(size);
        let starts: Vec<usize> = lines
            .iter()
            .map(|line| {
                let start = text.len();
                text.push_str(line);
                text.push('\n');
                start
            })
            .collect();
        for (range, token) in colours(&mut self.highlighter, config, &CONFIGS, &text) {
            spread(&mut found, &starts, lines, range, token);
        }
        found
    }
}

/// A whole file to parse, away from the UI thread: it takes a frame's worth of time.
pub(crate) struct Job {
    path: String,
    text: Arc<[String]>,
    max_bytes: usize,
}

impl Job {
    pub(crate) fn run(self) -> Parsed {
        let lines: Vec<&str> = self.text.iter().map(String::as_str).collect();
        Parsed {
            colours: Engine::new(self.max_bytes).lines(&self.path, &lines),
            path: self.path,
            text: self.text,
        }
    }
}

pub(crate) struct Parsed {
    path: String,
    text: Arc<[String]>,
    colours: Vec<Vec<Colour>>,
}

#[derive(Default)]
struct Post {
    queued: Vec<Job>,
    landed: Vec<Parsed>,
}

/// The parses wanted and done, shared with whoever runs them.
#[derive(Clone, Default)]
pub(crate) struct Mail(Rc<RefCell<Post>>);

impl Mail {
    pub(crate) fn take(&self) -> Vec<Job> {
        std::mem::take(&mut self.0.borrow_mut().queued)
    }

    pub(crate) fn land(&self, parsed: Parsed) {
        self.0.borrow_mut().landed.push(parsed);
    }
}

/// A file parsed whole, or being parsed while `colours` is `None`.
struct Whole {
    path: String,
    text: Arc<[String]>,
    colours: Option<Vec<Vec<Colour>>>,
}

pub struct Syntax {
    engine: Engine,
    /// The new side of each file that has its text, in the diff's order.
    texts: Vec<Option<Arc<[String]>>>,
    whole: HashMap<usize, Whole>,
    mail: Mail,
    hunks: HashMap<(HunkId, bool, usize), Vec<Vec<Colour>>>,
}

/// Lines of a hunk parsed at once: a hunk padded to its whole file is as large as the file.
const PART_LINES: usize = 500;

impl std::fmt::Debug for Syntax {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Syntax")
            .field("max_bytes", &self.engine.max_bytes)
            .field("cached", &(self.whole.len(), self.hunks.len()))
            .finish_non_exhaustive()
    }
}

impl Syntax {
    /// Skips a text over `max_bytes`; zero turns highlighting off.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            engine: Engine::new(max_bytes),
            texts: Vec::new(),
            whole: HashMap::new(),
            mail: Mail::default(),
            hunks: HashMap::new(),
        }
    }

    /// Call when the files change, with the new side of each that has it. A file whose text stays keeps its colours.
    pub fn reset(&mut self, texts: Vec<Option<Vec<String>>>) {
        let old: HashSet<Arc<[String]>> = std::mem::take(&mut self.texts)
            .into_iter()
            .flatten()
            .collect();
        self.texts = texts
            .into_iter()
            .map(|text| {
                text.map(|text| {
                    old.get(text.as_slice())
                        .map_or_else(|| Arc::from(text), Arc::clone)
                })
            })
            .collect();
        // A file added or removed ahead moves the others.
        let mut parsed: Vec<Whole> = self.whole.drain().map(|(_, whole)| whole).collect();
        self.whole = self
            .texts
            .iter()
            .enumerate()
            .filter_map(|(file, text)| {
                let text = text.as_ref()?;
                let at = parsed
                    .iter()
                    .position(|whole| Arc::ptr_eq(&whole.text, text))?;
                Some((file, parsed.swap_remove(at)))
            })
            .collect();
        self.hunks.clear();
    }

    pub(crate) fn mail(&self) -> Mail {
        self.mail.clone()
    }

    /// Empty when the language is unknown, the text too big, or a whole file still being parsed.
    pub fn line(&mut self, files: &[FileDiff], id: HunkId, index: usize) -> &[Colour] {
        let Some(file) = files.get(id.file) else {
            return &[];
        };
        let Some(line) = file
            .hunks
            .get(id.hunk)
            .and_then(|hunk| hunk.lines.get(index))
        else {
            return &[];
        };
        let new = line.kind != LineKind::Removed;
        let at = new
            .then(|| self.held(id.file, line.no, &line.text))
            .flatten();
        if let Some(at) = at {
            return self.whole(id.file, &file.path, at);
        }
        let engine = &mut self.engine;
        let part = index / PART_LINES;
        self.hunks
            .entry((id, new, part))
            .or_insert_with(|| side(engine, file, id.hunk, new, part))
            .get(index % PART_LINES)
            .map_or(&[], Vec::as_slice)
    }

    /// Where the file's text holds this line, so a stale text colours nothing wrong.
    fn held(&self, file: usize, no: usize, line: &str) -> Option<usize> {
        let text = self.texts.get(file)?.as_ref()?;
        let at = no.checked_sub(1)?;
        let same = text.get(at)?.trim_end_matches('\r') == line.trim_end_matches('\r');
        (same && self.fits(text)).then_some(at)
    }

    /// One line of a file parsed whole, which the first call only asks for.
    fn whole(&mut self, file: usize, path: &str, at: usize) -> &[Colour] {
        self.receive();
        if self.whole.get(&file).is_none_or(|whole| whole.path != path) {
            self.ask(file, path);
        }
        self.whole
            .get(&file)
            .and_then(|whole| whole.colours.as_ref()?.get(at))
            .map_or(&[], Vec::as_slice)
    }

    fn ask(&mut self, file: usize, path: &str) {
        let Some(text) = self.texts.get(file).and_then(Option::as_ref) else {
            return;
        };
        if Grammar::for_path(path).is_none() {
            return;
        }
        self.whole.insert(
            file,
            Whole {
                path: path.to_owned(),
                text: Arc::clone(text),
                colours: None,
            },
        );
        self.mail.0.borrow_mut().queued.push(Job {
            path: path.to_owned(),
            text: Arc::clone(text),
            max_bytes: self.engine.max_bytes,
        });
    }

    /// Drops a parse of a text that is no longer the file's.
    fn receive(&mut self) {
        let landed = std::mem::take(&mut self.mail.0.borrow_mut().landed);
        for parsed in landed {
            for whole in self
                .whole
                .values_mut()
                .filter(|whole| whole.path == parsed.path && Arc::ptr_eq(&whole.text, &parsed.text))
            {
                whole.colours = Some(parsed.colours.clone());
            }
        }
    }

    /// A text over the limit leaves the file to the per-hunk parse.
    fn fits(&self, text: &[String]) -> bool {
        let size: usize = text.iter().map(|line| line.len().saturating_add(1)).sum();
        size <= self.engine.max_bytes.min(MAX_WHOLE_BYTES)
    }
}

/// One side of one part of a hunk, indexed as the part's lines.
fn side(
    engine: &mut Engine,
    file: &FileDiff,
    hunk: usize,
    new: bool,
    part: usize,
) -> Vec<Vec<Colour>> {
    let Some(hunk) = file.hunks.get(hunk) else {
        return Vec::new();
    };
    let held = hunk.lines.chunks(PART_LINES).nth(part).unwrap_or_default();
    let (at, lines): (Vec<usize>, Vec<&str>) = held
        .iter()
        .enumerate()
        .filter(|(_, line)| match line.kind {
            LineKind::Context => true,
            LineKind::Added => new,
            LineKind::Removed => !new,
        })
        .map(|(at, line)| (at, line.text.as_str()))
        .unzip();
    let mut found: Vec<Vec<Colour>> = vec![Vec::new(); held.len()];
    for (at, colours) in at.into_iter().zip(engine.lines(&file.path, &lines)) {
        if let Some(slot) = found.get_mut(at) {
            *slot = colours;
        }
    }
    found
}

/// [`Syntax`] as the port a toolkit-free pane takes, keeping its last answer.
#[derive(Debug)]
pub struct Painter(RefCell<Painted>);

#[derive(Debug)]
struct Painted {
    syntax: Syntax,
    last: HashMap<(String, String), Vec<Vec<Colour>>>,
}

/// Texts a [`Painter`] keeps before it starts over.
const PAINTED: usize = 64;

impl Painter {
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self(RefCell::new(Painted {
            syntax: Syntax::new(max_bytes.min(MAX_WHOLE_BYTES)),
            last: HashMap::new(),
        }))
    }
}

impl Highlight for Painter {
    fn highlight(&self, path: &str, lines: &[&str]) -> Vec<Vec<Colour>> {
        let Ok(mut painted) = self.0.try_borrow_mut() else {
            return Vec::new();
        };
        let Painted { syntax, last } = &mut *painted;
        if last.len() >= PAINTED {
            last.clear();
        }
        last.entry((path.to_owned(), lines.join("\n")))
            .or_insert_with(|| syntax.engine.lines(path, lines))
            .clone()
    }
}

/// Innermost colour of each run, in order, not overlapping.
fn colours(
    highlighter: &mut Highlighter,
    config: &HighlightConfiguration,
    configs: &Configs,
    text: &str,
) -> Vec<(Range<usize>, Token)> {
    let inject = |name: &str| configs.inline().filter(|_| name == "markdown_inline");
    let Ok(events) = highlighter.highlight(config, text.as_bytes(), None, None, inject) else {
        return Vec::new();
    };
    let mut open: Vec<Option<Token>> = Vec::new();
    let mut found = Vec::new();
    for event in events.map_while(Result::ok) {
        match event {
            HighlightEvent::HighlightStart(class) => {
                open.push(CLASSES.get(class.0).map(|(_, token)| *token));
            }
            HighlightEvent::HighlightEnd => {
                open.pop();
            }
            HighlightEvent::Source { start, end } => {
                if let Some(Some(token)) = open.last() {
                    found.push((start..end, *token));
                }
            }
        }
    }
    found
}

/// Cuts a run over the lines it covers; `starts` is each line's offset in the joined text.
fn spread(
    found: &mut [Vec<Colour>],
    starts: &[usize],
    lines: &[&str],
    range: Range<usize>,
    token: Token,
) {
    let first = starts
        .partition_point(|start| *start <= range.start)
        .saturating_sub(1);
    for ((slot, start), line) in found
        .iter_mut()
        .zip(starts)
        .zip(lines)
        .skip(first)
        .take_while(|((_, start), _)| **start < range.end)
    {
        let from = range.start.max(*start);
        let to = range.end.min(start.saturating_add(line.len()));
        if from < to {
            slot.push(Colour {
                range: from.saturating_sub(*start)..to.saturating_sub(*start),
                token,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    fn files(path: &str) -> Vec<FileDiff> {
        parse_diff(&format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,2 @@\n fn one() {{}}\n-let a = 1;\n+let b = \"x\"; // note\n"
        ))
        .unwrap_or_default()
    }

    fn id() -> HunkId {
        HunkId { file: 0, hunk: 0 }
    }

    /// Runs the parses asked for, as the pane does off the UI thread; says how many there were.
    fn settle(syntax: &Syntax) -> usize {
        let mail = syntax.mail();
        let jobs = mail.take();
        let count = jobs.len();
        for job in jobs {
            mail.land(job.run());
        }
        count
    }

    #[test]
    fn rust_lines_get_keyword_string_and_comment_slots_per_side() {
        let files = files("a.rs");
        let mut syntax = Syntax::new(10_000);
        let context = syntax.line(&files, id(), 0).to_vec();
        let removed = syntax.line(&files, id(), 1).to_vec();
        let added = syntax.line(&files, id(), 2).to_vec();
        assert_eq!(
            (context.first().cloned(), removed.first().cloned()),
            (
                Some(Colour {
                    range: 0..2,
                    token: Token::SyntaxKeyword
                }),
                Some(Colour {
                    range: 0..3,
                    token: Token::SyntaxKeyword
                })
            )
        );
        let tokens: Vec<Token> = added.iter().map(|colour| colour.token).collect();
        assert_eq!(
            (
                tokens.contains(&Token::SyntaxString),
                tokens.last().copied()
            ),
            (true, Some(Token::SyntaxComment))
        );
    }

    #[test]
    fn every_grammar_colours_its_own_text() {
        use Token::{SyntaxComment as Comment, SyntaxKeyword as Keyword, SyntaxString as Text};
        let painter = Painter::new(10_000);
        let long = "let a = 1;\n".repeat(7_000);
        let lines: Vec<&str> = long.lines().collect();
        assert_eq!(
            Painter::new(usize::MAX)
                .highlight("a.rs", &lines)
                .into_iter()
                .flatten()
                .count(),
            0
        );
        let cases = [
            ("a.rs", "let a = 1;", Keyword),
            ("a.ts", "const a: string = 'x';", Keyword),
            ("a.tsx", "const a = <b c=\"d\">{e}</b>;", Text),
            ("a.js", "return 1;", Keyword),
            ("a.json", "{\"a\": \"b\"}", Text),
            ("a.toml", "a = \"b\"", Text),
            ("a.yaml", "a: \"b\"", Text),
            ("a.md", "# Title", Keyword),
            ("a.md", "say `code` here", Text),
            ("a.sh", "if true; then echo; fi", Keyword),
            ("a.nix", "{ a = 1; } # note", Comment),
        ];

        let plain: Vec<(&str, &str)> = cases
            .iter()
            .filter(|(path, line, token)| {
                !painter
                    .highlight(path, &[line])
                    .iter()
                    .flatten()
                    .any(|colour| colour.token == *token)
            })
            .map(|(path, line, _)| (*path, *line))
            .collect();

        assert_eq!(plain, Vec::<(&str, &str)>::new());
    }

    #[test]
    fn a_hunk_inside_a_block_comment_is_a_comment_when_the_file_text_is_known() {
        let files = parse_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -2,1 +2,1 @@\n let inside = 1;\n",
        )
        .unwrap_or_default();
        let text = ["/*", "let inside = 1;", "*/"].map(str::to_owned).to_vec();
        let stale = ["/*", "something else", "*/"].map(str::to_owned).to_vec();
        let mut syntax = Syntax::new(10_000);
        let mut first = |texts| {
            syntax.reset(texts);
            syntax.line(&files, id(), 0);
            settle(&syntax);
            syntax
                .line(&files, id(), 0)
                .first()
                .map(|colour| colour.token)
        };

        assert_eq!(
            (
                first(vec![Some(text)]),
                first(vec![Some(stale)]),
                first(Vec::new())
            ),
            (
                Some(Token::SyntaxComment),
                Some(Token::SyntaxKeyword),
                Some(Token::SyntaxKeyword)
            )
        );
    }

    #[test]
    fn a_whole_file_is_plain_until_its_parse_lands_and_a_stale_parse_is_dropped() {
        let files = files("a.rs");
        let text = |first: &str| {
            vec![Some(
                [first, "let b = \"x\"; // note"]
                    .map(str::to_owned)
                    .to_vec(),
            )]
        };
        let mut syntax = Syntax::new(10_000);
        let coloured = |syntax: &mut Syntax| !syntax.line(&files, id(), 2).is_empty();

        syntax.reset(text("fn one() {}"));
        let before = coloured(&mut syntax);
        let asked = settle(&syntax);
        let after = coloured(&mut syntax);
        syntax.reset(text("fn one() {}"));
        let kept = (coloured(&mut syntax), settle(&syntax));
        syntax.reset(text("fn two() {}"));
        let replaced = coloured(&mut syntax);
        let late = syntax.mail().take();
        syntax.reset(text("fn three() {}"));
        coloured(&mut syntax);
        for job in late {
            syntax.mail().land(job.run());
        }
        let stale = coloured(&mut syntax);

        assert_eq!(
            (before, asked, after, kept, replaced, stale),
            (false, 1, true, (true, 0), false, false)
        );
    }

    #[test]
    fn a_file_that_moves_in_the_diff_keeps_its_parse_done_or_pending() {
        let text = || Some(vec!["fn one() {}".to_owned()]);
        let mut syntax = Syntax::new(10_000);
        syntax.reset(vec![text()]);
        syntax.whole(0, "a.rs", 0);
        syntax.reset(vec![None, text()]);
        let asked = settle(&syntax);
        let landed = !syntax.whole(1, "a.rs", 0).is_empty();
        syntax.reset(vec![text()]);
        let moved = !syntax.whole(0, "a.rs", 0).is_empty();

        assert_eq!((asked, landed, moved, settle(&syntax)), (1, true, true, 0));
    }

    #[test]
    fn a_long_hunk_is_parsed_in_parts() {
        let body = " let a = 1;\n".repeat(600);
        let files = parse_diff(&format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,601 +1,601 @@\n /*\n{body}"
        ))
        .unwrap_or_default();
        let mut syntax = Syntax::new(100_000);
        let mut at = |index| {
            syntax
                .line(&files, id(), index)
                .first()
                .map(|colour| colour.token)
        };

        assert_eq!(
            (at(1), at(550)),
            (Some(Token::SyntaxComment), Some(Token::SyntaxKeyword))
        );
    }

    #[test]
    fn unknown_languages_and_oversized_hunks_stay_plain() {
        let mut syntax = Syntax::new(10_000);
        let text = files("a.txt");
        let big = files("a.rs");
        let mut tiny = Syntax::new(4);
        assert_eq!(
            (
                syntax.line(&text, id(), 0).is_empty(),
                tiny.line(&big, id(), 0).is_empty()
            ),
            (true, true)
        );
    }
}
