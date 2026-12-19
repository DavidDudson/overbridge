//! The transcript model: a deterministic 10,000-entry conversation, a small markdown parser and a code tokenizer.
//! Parsing happens once per entry (and again for the streaming tail on every delta).

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Inline {
    Code,
    Bold,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Keyword,
    Text,
    Number,
    Comment,
}

pub enum Block {
    Heading(String),
    Paragraph(String, Vec<(Range<usize>, Inline)>),
    Bullet(String, Vec<(Range<usize>, Inline)>),
    Code(Vec<(String, Vec<(Range<usize>, Token)>)>),
}

pub enum Entry {
    User(String),
    Assistant { raw: String, blocks: Vec<Block> },
    Tool { name: String, input: String, output: Vec<String> },
}

const KEYWORDS: [&str; 12] = ["fn", "let", "mut", "pub", "struct", "impl", "match", "if", "else", "for", "in", "return"];

fn inline_spans(text: &str) -> Vec<(Range<usize>, Inline)> {
    let mut spans = Vec::new();
    let mut open: Option<(usize, Inline)> = None;
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let next_two = text.get(index..index + 2);
        let (kind, width) = match (bytes[index], next_two) {
            (b'`', _) => (Some(Inline::Code), 1),
            (b'*', Some("**")) => (Some(Inline::Bold), 2),
            _ => (None, 1),
        };
        match (kind, open) {
            (Some(found), Some((start, current))) if found == current => {
                spans.push((start..index + width, found));
                open = None;
            }
            (Some(found), None) => open = Some((index, found)),
            _ => {}
        }
        index += width;
    }
    spans
}

fn tokens(line: &str) -> Vec<(Range<usize>, Token)> {
    let mut found = Vec::new();
    if let Some(at) = line.find("//") {
        found.push((at..line.len(), Token::Comment));
    }
    let limit = found.first().map_or(line.len(), |(range, _)| range.start);
    let mut start = None;
    for (index, character) in line[..limit].char_indices().chain(std::iter::once((limit, ' '))) {
        let word = character.is_alphanumeric() || character == '_';
        match (word, start) {
            (true, None) => start = Some(index),
            (false, Some(begin)) => {
                let text = &line[begin..index];
                if KEYWORDS.contains(&text) {
                    found.push((begin..index, Token::Keyword));
                } else if text.chars().all(|digit| digit.is_ascii_digit()) {
                    found.push((begin..index, Token::Number));
                }
                start = None;
            }
            _ => {}
        }
    }
    found.sort_by_key(|(range, _)| range.start);
    found
}

pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut code: Option<Vec<(String, Vec<(Range<usize>, Token)>)>> = None;
    for line in text.lines() {
        if line.starts_with("```") {
            match code.take() {
                Some(lines) => blocks.push(Block::Code(lines)),
                None => code = Some(Vec::new()),
            }
        } else if let Some(lines) = code.as_mut() {
            lines.push((line.to_owned(), tokens(line)));
        } else if let Some(heading) = line.strip_prefix("# ") {
            blocks.push(Block::Heading(heading.to_owned()));
        } else if let Some(item) = line.strip_prefix("- ") {
            blocks.push(Block::Bullet(item.to_owned(), inline_spans(item)));
        } else if !line.trim().is_empty() {
            blocks.push(Block::Paragraph(line.to_owned(), inline_spans(line)));
        }
    }
    if let Some(lines) = code {
        blocks.push(Block::Code(lines));
    }
    blocks
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % bound
    }
}

const WORDS: [&str; 16] = [
    "the", "session", "stream", "event", "pane", "render", "frame", "budget", "window", "message", "token", "cache",
    "layout", "scroll", "queue", "worker",
];

fn sentence(rng: &mut Lcg, words: u64) -> String {
    let mut text = String::new();
    for _ in 0..words {
        text.push_str(WORDS[rng.next(WORDS.len() as u64) as usize]);
        text.push(' ');
    }
    format!("{}.", text.trim_end())
}

fn code_block(rng: &mut Lcg, lines: u64) -> String {
    let mut text = String::from("```rust\n");
    for line in 0..lines {
        let indent = "    ".repeat(rng.next(3) as usize);
        match rng.next(4) {
            0 => text.push_str(&format!("{indent}let value_{line} = compute({line}, {});\n", rng.next(900))),
            1 => text.push_str(&format!("{indent}// {}\n", sentence(rng, 4))),
            2 => text.push_str(&format!("{indent}if value_{line} > 10 {{ return value_{line}; }}\n")),
            _ => text.push_str(&format!("{indent}pub fn step_{line}(mut state: State) -> State {{ state }}\n")),
        }
    }
    text.push_str("```\n");
    text
}

pub fn assistant_text(rng_seed: u64) -> String {
    let mut rng = Lcg(rng_seed);
    let mut text = format!("# {}\n", sentence(&mut rng, 3));
    for _ in 0..rng.next(3) + 1 {
        text.push_str(&format!("{} Use `{}` and **{}** here.\n", sentence(&mut rng, 18), WORDS[rng.next(16) as usize], WORDS[rng.next(16) as usize]));
    }
    for _ in 0..rng.next(4) {
        text.push_str(&format!("- {}\n", sentence(&mut rng, 8)));
    }
    if rng.next(3) == 0 {
        let lines = 6 + rng.next(14);
        text.push_str(&code_block(&mut rng, lines));
    }
    text
}

/// A deterministic transcript of `count` entries: a user turn, an assistant answer, a tool call, repeated.
pub fn generate(count: usize) -> Vec<Entry> {
    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let seed = index as u64 + 1;
        let mut rng = Lcg(seed);
        entries.push(match index % 3 {
            0 => {
                let words = 6 + rng.next(30);
                Entry::User(sentence(&mut rng, words))
            }
            1 => {
                let raw = assistant_text(seed);
                let blocks = parse(&raw);
                Entry::Assistant { raw, blocks }
            }
            _ => Entry::Tool {
                name: "Bash".to_owned(),
                input: format!("cargo test -p crate_{} -- --nocapture", rng.next(60)),
                output: (0..4 + rng.next(30)).map(|line| format!("test case_{line} ... ok ({} ms)", rng.next(90))).collect(),
            },
        });
    }
    entries
}
