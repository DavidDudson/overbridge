//! What a Bash call is, for history, without its text.

use std::collections::HashSet;
use std::sync::LazyLock;

use regress::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::js::{
    self, group, is_match, is_ws, re, replace_with, sub, trim, utf16_len, utf16_prefix, words,
};
use crate::shell_view::shell_view;
use crate::tokens::{command_pieces, tokens};
use crate::vocab::Vocabulary;

pub const MAX_PATTERN: usize = 200;

/// Programs whose next word (subcommand or task) is kept in the pattern, besides the providers': `git status`.
const SUBCOMMANDS: [&str; 14] = [
    "git",
    "nix",
    "docker",
    "kubectl",
    "systemctl",
    "go",
    "brew",
    "terraform",
    "helm",
    "overbridge",
    "tmux",
    "just",
    "make",
    "mise",
];

/// Second subcommand verbs worth keeping, besides the providers': `docker compose up`.
fn second_level(program: &str, vocabulary: Vocabulary) -> &'static [&'static str] {
    match program {
        "docker" => &["compose", "container", "image", "volume", "network"],
        "kubectl" => &["config", "rollout"],
        "overbridge" => &[
            "review", "ci", "ship", "config", "repo", "server", "stats", "watch", "silence",
            "mods", "prs",
        ],
        _ => vocabulary.second_level(program),
    }
}

/// They run the command after them, as the providers' runners do.
const RUNNERS: [&str; 6] = ["xargs", "timeout", "env", "time", "nice", "sudo"];

/// Words that open a clause of a compound command; the command after them is the one that runs.
const LEAD: [&str; 9] = [
    "do", "then", "else", "elif", "if", "while", "until", "!", "{",
];

/// Shell keywords, kept as they are.
const KEYWORDS: [&str; 16] = [
    "for", "while", "until", "do", "done", "if", "then", "else", "elif", "fi", "in", "case",
    "esac", "!", "{", "}",
];

/// The only words (Nx or just targets) kept after a `program:` prefix.
const TARGETS: [&str; 12] = [
    "build",
    "test",
    "lint",
    "typecheck",
    "serve",
    "e2e",
    "format",
    "dev",
    "start",
    "up",
    "down",
    "check",
];

const SETUP_WORDS: [&str; 8] = [
    "cd", "set", "export", "unset", "source", ".", "shopt", "umask",
];
const LOOP_WORDS: [&str; 3] = ["for", "while", "until"];

static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| re(r"^\w+=", ""));
static REDIRECT: LazyLock<Regex> = LazyLock::new(|| re(r"^\d*(?:>>?|<<?|&>|>&)", ""));
static LONG_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"^--[A-Za-z][\w-]*(?:=.*)?$", ""));
static EQ_REST: LazyLock<Regex> = LazyLock::new(|| re(r"=.*$", ""));
static SHORT_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"^-[A-Za-z][\w-]*(?:=.*)?$", ""));
static SHORT_CLUSTER: LazyLock<Regex> = LazyLock::new(|| re(r"^-[A-Za-z]{1,3}$", ""));
static URL: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z]+://", "i"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"^-?\d+$", ""));
static HEX: LazyLock<Regex> = LazyLock::new(|| re(r"^[0-9a-f]{7,64}$", "i"));
static DIGIT: LazyLock<Regex> = LazyLock::new(|| re(r"\d", ""));
static HEX_LETTER: LazyLock<Regex> = LazyLock::new(|| re(r"[a-f]", "i"));
static TARGET: LazyLock<Regex> = LazyLock::new(|| re(r"^[\w.@/-]+:([a-z][\w-]*)$", ""));
static DOTFILE: LazyLock<Regex> = LazyLock::new(|| re(r"^\.[^/]*$", ""));
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| re(r"\.(\w{1,6})$", ""));
static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:P(?:\.\w+)?|A|N|S|H|URL|\$)$", ""));
static PROGRAM: LazyLock<Regex> = LazyLock::new(|| re(r"^[\w.+-]+$", ""));
static SUBWORD: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z][a-z0-9:_-]*$", ""));
static SHELLS: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:bash|sh|zsh|dash)$", ""));
static DASH_C: LazyLock<Regex> = LazyLock::new(|| re(r"^-\w*c$", ""));
static QUOTE_WRAPPED: LazyLock<Regex> = LazyLock::new(|| re(r#"^(["']).*\1$"#, "s"));
static DURATION: LazyLock<Regex> = LazyLock::new(|| re(r"^\d+[smhd]?$", ""));
static INTERPRETERS: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:python[\d.]*|node|bun|deno|ruby|perl)$", ""));
static MODULE_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:@[\w.-]+/)?[\w.-]+", ""));
static WRITES: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"\.write(?:_text|_bytes|FileSync|File)?\(|open\([^)]*['"][wax]\+?b?['"]|json\.dump\(|Bun\.write\(|writeFileSync\(|fs\.(?:rename|copyFile)"#,
        "g",
    )
});
static READS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"open\(|\.read_text\(|\.read_bytes\(|json\.load\(|readFileSync\(|Bun\.file\(|readdirSync\(|\.glob\(|rglob\(|os\.walk\(|listdir\(",
        "g",
    )
});
static PY_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\s*(?:import|from)\s+([A-Za-z_]\w*)", "gm"));
static JS_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?:require\(\s*|from\s+|import\s+)['"]([^'"]+)['"]"#, "g"));
static HEREDOC_BODY: LazyLock<Regex> =
    LazyLock::new(|| re(r#"<<-?\s*['"]?(\w+)['"]?[^\n]*\n([\s\S]*?)\n\s*\1\b"#, ""));
static SNIPPET: LazyLock<Regex> =
    LazyLock::new(|| re(r#"\s-[ce]\s+(["'])([\s\S]*?)\1(?:\s|$)"#, ""));
static MODULE_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"\s-m\s", ""));
static NAMED_FILE: LazyLock<Regex> = LazyLock::new(|| re(r"\.\w+(?:\s|$)", ""));
static JSON_USE: LazyLock<Regex> =
    LazyLock::new(|| re(r"json\.(?:load|dump)|JSON\.(?:parse|stringify)", ""));
static SEGMENT_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"&&|\|\||;|\||\n", "g"));
static DO_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"^do\b", ""));
static DO_STRIP: LazyLock<Regex> = LazyLock::new(|| re(r"^do\s*", ""));
static EXIT_CODE: LazyLock<Regex> = LazyLock::new(|| re(r"Exit code (\d+)", "i"));
static CHECK_KIND: LazyLock<Regex> =
    LazyLock::new(|| re(r"overbridge check failed \[([a-z ]+)\]", ""));

static FAIL_CLASSES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"overbridge guard|PreToolUse.*hook|permission denied for|was blocked|not allowed", "refused"),
        (r"command not found", "command not found"),
        (r"no such file or directory|ENOENT", "no such file"),
        (r"permission denied|EACCES", "permission denied"),
        (r"syntax error|unexpected token|unterminated", "shell syntax"),
        (r"unknown option|unrecognized (?:option|argument)|invalid option|unknown flag|unexpected argument", "bad flag"),
        (r"timed out|timeout|exit code 124", "timeout"),
        (r"exit code 137|killed|out of memory", "killed"),
        (r"already exists", "already exists"),
        (r"merge conflict|conflict", "conflict"),
        (r"rate limit|api rate|HTTP 429|HTTP 403", "rate limit"),
        (r"ECONNREFUSED|could not resolve|connection (?:refused|reset)|network is unreachable", "network"),
        (r"not found|does not exist|unknown command|no such", "not found"),
        (r"usage:", "usage"),
    ]
    .into_iter()
    .map(|(pattern, ch)| (re(pattern, "i"), ch))
    .collect()
});

struct Tokenizer {
    chars: Vec<char>,
    index: usize,
    word: String,
    out: Vec<String>,
    quote: Option<char>,
}

impl Tokenizer {
    fn flush(&mut self) {
        if !self.word.is_empty() {
            self.out.push(std::mem::take(&mut self.word));
        }
    }

    fn push_escaped(&mut self) {
        self.index = self.index.saturating_add(1);
        self.word.extend(self.chars.get(self.index));
    }

    fn quoted(&mut self, ch: char, open: char) {
        self.word.push(ch);

        if ch == '\\' && open == '"' {
            self.push_escaped();
        } else if ch == open {
            self.quote = None;
        }
    }

    fn operator(&mut self, ch: char) {
        self.flush();

        if self.chars.get(self.index.saturating_add(1)) == Some(&ch) {
            self.out.push(format!("{ch}{ch}"));
            self.index = self.index.saturating_add(1);
        } else {
            self.out.push(if ch == '|' { "|" } else { ";" }.to_owned());
        }
    }

    fn step(&mut self, ch: char) {
        if let Some(open) = self.quote {
            return self.quoted(ch, open);
        }

        let prev = self
            .index
            .checked_sub(1)
            .and_then(|before| self.chars.get(before))
            .copied();

        match ch {
            '\'' | '"' => {
                self.quote = Some(ch);
                self.word.push(ch);
            }
            '\\' => {
                self.word.push(ch);
                self.push_escaped();
            }
            '\n' | ';' => {
                self.flush();
                self.out.push(";".to_owned());
            }
            _ if is_ws(ch) => self.flush(),
            '&' | '|' if prev != Some('>') && prev != Some('<') => self.operator(ch),
            _ => self.word.push(ch),
        }
    }
}

/// Splits into words and operators (`&&`, `||`, `;`, `|`, newline); quoted text stays inside its word.
#[must_use]
pub fn tokenize(text: &str) -> Vec<String> {
    if let Some(found) = tokens(text) {
        return found
            .into_iter()
            .map(|token| {
                token.operator.map_or_else(
                    || {
                        text.get(token.start..token.end)
                            .unwrap_or_default()
                            .to_owned()
                    },
                    str::to_owned,
                )
            })
            .collect();
    }

    let mut state = Tokenizer {
        chars: text.chars().collect(),
        index: 0,
        word: String::new(),
        out: Vec::new(),
        quote: None,
    };

    while let Some(&ch) = state.chars.get(state.index) {
        state.step(ch);
        state.index = state.index.saturating_add(1);
    }

    state.flush();

    state.out
}

fn is_operator(token: &str) -> bool {
    matches!(token, "&&" | "||" | ";" | "|")
}

fn assignment(word: &str) -> bool {
    is_match(&ASSIGNMENT, word)
}

/// A flag is kept by name; anything that is data becomes a placeholder.
pub fn collapse_word(word: &str) -> String {
    if is_match(&REDIRECT, word) {
        return ">".to_owned();
    }

    if is_match(&LONG_FLAG, word) {
        return replace_with(&EQ_REST, word, false, |_| String::new());
    }

    // a short flag may carry its value glued on (`-pSECRET`): keep the flag letter or a short cluster, drop the rest
    if is_match(&SHORT_FLAG, word) {
        return if is_match(&SHORT_CLUSTER, word) {
            word.to_owned()
        } else {
            sub(word, 0, 2).to_owned()
        };
    }

    if assignment(word) {
        return "VAR=".to_owned();
    }

    if word.starts_with('$') {
        return "$".to_owned();
    }

    if word.starts_with(['"', '\'']) {
        return "S".to_owned();
    }

    if is_match(&URL, word) {
        return "URL".to_owned();
    }

    if is_match(&NUMBER, word) {
        return "N".to_owned();
    }

    if is_match(&HEX, word) && is_match(&DIGIT, word) && is_match(&HEX_LETTER, word) {
        return "H".to_owned();
    }

    if let Some(found) = TARGET.find(word) {
        return match group(&found, word, 1) {
            Some(token) if TARGETS.contains(&token) => format!("A:{token}"),
            _ => "A".to_owned(),
        };
    }

    // a jq filter or a dotfile has a leading dot and no folder
    if is_match(&DOTFILE, word) {
        return "A".to_owned();
    }

    let ext = EXTENSION
        .find(word)
        .and_then(|found| group(&found, word, 1));

    if word.contains('/') || ext.is_some() {
        return ext.map_or_else(|| "P".to_owned(), |ext| format!("P.{ext}"));
    }

    "A".to_owned()
}

/// `P P P` becomes `P+`.
fn squeeze(words: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut count = 0_usize;

    for word in words {
        let repeats = is_match(&PLACEHOLDER, word)
            && out
                .last()
                .is_some_and(|last| last.strip_suffix('+').unwrap_or(last) == word);

        if repeats {
            if let (0, Some(last)) = (count, out.last_mut()) {
                last.push('+');
            }

            count = count.saturating_add(1);
        } else {
            out.push(word.clone());
            count = 0;
        }
    }

    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PatternResult {
    pub pattern: String,
    pub segs: usize,
    pub pipes: usize,
}

fn collapsed(words: &[String]) -> Vec<String> {
    squeeze(
        &words
            .iter()
            .map(|word| collapse_word(word))
            .collect::<Vec<_>>(),
    )
}

/// `overbridge check|shell <repo> -- cmd` carries the pattern of `cmd`.
fn segment_pattern(words: &[String], depth: usize, vocabulary: Vocabulary) -> String {
    let all_assignments = words.iter().all(|word| assignment(word));
    let mut list: Vec<String> = words
        .iter()
        .filter(|word| !assignment(word) || all_assignments)
        .cloned()
        .collect();
    let mut lead = take_lead(&mut list);

    if !lead.is_empty() {
        lead.push(segment_pattern(&list, depth, vocabulary));

        return lead.join(" ");
    }

    let first = list.first().map_or("", String::as_str);

    if KEYWORDS.contains(&first) {
        return keyword_pattern(&list);
    }

    let program = unquote_ends(first)
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned();

    if !is_match(&PROGRAM, &program) {
        return collapsed(&list).join(" ");
    }

    let rest: Vec<String> = list.iter().skip(1).cloned().collect();

    program_pattern(&program, rest, depth, vocabulary)
}

fn take_lead(list: &mut Vec<String>) -> Vec<String> {
    let mut lead: Vec<String> = Vec::new();

    while list.len() > 1
        && list
            .first()
            .is_some_and(|word| LEAD.contains(&word.as_str()))
    {
        lead.push(list.remove(0));
    }

    lead
}

fn keyword_pattern(list: &[String]) -> String {
    let mapped: Vec<String> = list
        .iter()
        .enumerate()
        .map(|(index, word)| {
            if index == 0 || KEYWORDS.contains(&word.as_str()) {
                word.clone()
            } else {
                collapse_word(word)
            }
        })
        .collect();

    squeeze(&mapped).join(" ")
}

fn program_pattern(
    program: &str,
    mut rest: Vec<String>,
    depth: usize,
    vocabulary: Vocabulary,
) -> String {
    if depth < 2 {
        let nested = shell_pattern(program, &rest, depth, vocabulary)
            .or_else(|| runner_pattern(program, &rest, depth, vocabulary));

        if let Some(found) = nested {
            return found;
        }
    }

    let mut out = vec![program.to_owned()];
    let sub_word = rest.first().cloned();

    take_subcommands(
        program,
        sub_word.as_deref(),
        &mut out,
        &mut rest,
        vocabulary,
    );

    let sub_word = sub_word.as_deref();

    if let Some(found) = wrapped_pattern((program, sub_word), &out, &rest, depth, vocabulary) {
        return found;
    }

    out.extend(rest.iter().map(|word| collapse_word(word)));

    squeeze(&out).join(" ")
}

/// `sh -c '<body>'` carries the pattern of its body.
fn shell_pattern(
    program: &str,
    rest: &[String],
    depth: usize,
    vocabulary: Vocabulary,
) -> Option<String> {
    if !is_match(&SHELLS, program) {
        return None;
    }

    let body = rest
        .iter()
        .position(|word| is_match(&DASH_C, word))
        .and_then(|ch| rest.get(ch.saturating_add(1)))
        .filter(|body| is_match(&QUOTE_WRAPPED, body))?;
    let inner = sub(body, 1, body.len().saturating_sub(1));

    Some(format!(
        "{program} -c [{}]",
        pattern_of(inner, depth.saturating_add(1), vocabulary).pattern
    ))
}

/// `timeout 5 cmd` carries the pattern of `cmd`.
fn runner_pattern(
    program: &str,
    rest: &[String],
    depth: usize,
    vocabulary: Vocabulary,
) -> Option<String> {
    if !RUNNERS.contains(&program) && !vocabulary.is_runner(program) {
        return None;
    }

    let at = rest
        .iter()
        .position(|word| !word.starts_with('-') && !is_match(&DURATION, word))?;
    let head = collapsed(rest.get(..at).unwrap_or_default());
    let mut start = vec![program.to_owned()];

    start.extend(head);

    Some(format!(
        "{} {}",
        start.join(" "),
        segment_pattern(
            rest.get(at..).unwrap_or_default(),
            depth.saturating_add(1),
            vocabulary
        )
    ))
}

fn take_subcommands(
    program: &str,
    sub_word: Option<&str>,
    out: &mut Vec<String>,
    rest: &mut Vec<String>,
    vocabulary: Vocabulary,
) {
    let kept = SUBCOMMANDS.contains(&program) || vocabulary.keeps_subcommand(program);
    let Some(word) = sub_word.filter(|text| kept && is_match(&SUBWORD, text)) else {
        return;
    };

    out.push(word.to_owned());
    rest.remove(0);

    if second_level(program, vocabulary).contains(&word)
        && rest.first().is_some_and(|next| is_match(&SUBWORD, next))
    {
        out.push(rest.remove(0));
    }
}

fn wrapped_pattern(
    (program, sub_word): (&str, Option<&str>),
    out: &[String],
    rest: &[String],
    depth: usize,
    vocabulary: Vocabulary,
) -> Option<String> {
    if program != "overbridge" || depth >= 2 || !matches!(sub_word, Some("check" | "shell")) {
        return None;
    }

    let dash = rest.iter().position(|word| word == "--")?;
    let mut parts = out.to_vec();

    parts.extend(collapsed(rest.get(..dash).unwrap_or_default()));
    parts.push("--".to_owned());
    parts.push(segment_pattern(
        rest.get(dash.saturating_add(1)..).unwrap_or_default(),
        depth.saturating_add(1),
        vocabulary,
    ));

    Some(parts.join(" "))
}

fn unquote_ends(word: &str) -> &str {
    let word = word.strip_prefix(['\'', '"']).unwrap_or(word);

    word.strip_suffix(['\'', '"']).unwrap_or(word)
}

fn pattern_of(text: &str, depth: usize, vocabulary: Vocabulary) -> PatternResult {
    let mut parts: Vec<String> = Vec::new();
    let mut segment: Vec<String> = Vec::new();
    let mut segs = 0;
    let mut pipes = 0_usize;

    let close = |segment: &mut Vec<String>, parts: &mut Vec<String>, segs: &mut usize| {
        if let Some(first) = segment.first() {
            parts.push(segment_pattern(segment, depth, vocabulary));

            if !KEYWORDS.contains(&first.as_str()) {
                *segs = segs.saturating_add(1);
            }
        }

        segment.clear();
    };

    for token in tokenize(&shell_view(text)) {
        if is_operator(&token) {
            close(&mut segment, &mut parts, &mut segs);

            // a blank line or a leading operator joins nothing
            if parts.last().is_none_or(|pattern| is_operator(pattern)) {
                continue;
            }

            if token == "|" {
                pipes = pipes.saturating_add(1);
            }

            parts.push(token);
        } else {
            segment.push(token);
        }
    }

    close(&mut segment, &mut parts, &mut segs);

    while parts.last().is_some_and(|pattern| is_operator(pattern)) {
        parts.pop();
    }

    let pattern = parts.join(" ");
    let pattern = if utf16_len(&pattern) > MAX_PATTERN {
        format!("{}…", utf16_prefix(&pattern, MAX_PATTERN - 1))
    } else {
        pattern
    };

    PatternResult {
        pattern,
        segs,
        pipes,
    }
}

/// Empty when nothing is readable.
#[must_use]
pub fn bash_pattern(command: &str, vocabulary: Vocabulary) -> PatternResult {
    pattern_of(command, 0, vocabulary)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScriptProfile {
    pub interp: String,
    /// UTF-16 code units (serialised as `bytes`); 0 when the command only names the file.
    pub bytes: usize,
    pub imports: Vec<String>,
    pub reads: usize,
    pub writes: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub json: bool,
}

fn cut_at_separators(command: &str) -> Vec<&str> {
    let mut segments: Vec<&str> = Vec::new();
    let mut last = 0;

    for found in SEGMENT_SPLIT.find_iter(command) {
        segments.push(trim(sub(command, last, found.start())));
        last = found.end();
    }

    segments.push(trim(js::from(command, last)));
    segments.retain(|text| !text.is_empty());

    segments
}

fn runs_a_program(program: &str, flag: &str) -> bool {
    matches!(flag, "-exec" | "-execdir" | "-ok" | "-okdir" | "--pre")
        || flag.starts_with("--exec")
        || flag.starts_with("--pre=")
        || (program == "fd"
            && flag.starts_with('-')
            && !flag.starts_with("--")
            && flag.contains(['x', 'X']))
}

#[must_use]
pub fn searches(command: &str) -> bool {
    if ["$(", "`", "<(", ">("]
        .iter()
        .any(|mark| command.contains(mark))
    {
        return false;
    }

    command_pieces(command, true).is_some_and(|pieces| {
        pieces.iter().all(|piece| {
            let program = words(piece).next().unwrap_or_default();
            let name = program.rsplit('/').next().unwrap_or_default();

            matches!(
                name,
                "cd" | "rg" | "grep" | "fd" | "find" | "head" | "tail" | "wc" | "sort" | "uniq"
            ) && !words(piece).any(|word| runs_a_program(name, word))
        })
    })
}

/// The first segment that is not a setup word, or the first command of a loop body.
#[must_use]
pub fn running_segment(command: &str) -> String {
    let segments = command_pieces(command, true).map_or_else(
        || cut_at_separators(command),
        |pieces| {
            pieces
                .into_iter()
                .map(|piece| trim(piece.split('\n').next().unwrap_or_default()))
                .collect()
        },
    );

    let head = |text: &str| words(text).next().unwrap_or("").to_owned();
    let active: Vec<&str> = segments
        .iter()
        .copied()
        .filter(|text| !SETUP_WORDS.contains(&head(text).as_str()))
        .collect();
    let first = active
        .first()
        .or_else(|| segments.first())
        .copied()
        .unwrap_or("");

    if !LOOP_WORDS.contains(&head(first).as_str()) {
        return first.to_owned();
    }

    let at = active
        .iter()
        .enumerate()
        .position(|(index, text)| index > 0 && is_match(&DO_WORD, text));

    match at.and_then(|slot| active.get(slot).map(|text| (slot, *text))) {
        None => first.to_owned(),
        Some((slot, text)) => {
            let body = replace_with(&DO_STRIP, text, false, |_| String::new());

            if body.is_empty() {
                active
                    .get(slot.saturating_add(1))
                    .map_or_else(|| first.to_owned(), |name| (*name).to_owned())
            } else {
                body
            }
        }
    }
}

fn imports_of(body: &str, interp: &str) -> Vec<String> {
    let py = interp.starts_with("python");
    let finder: &Regex = if py { &PY_IMPORT } else { &JS_IMPORT };
    let mut names: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for found in finder.find_iter(body) {
        let Some(raw) = group(&found, body, 1) else {
            continue;
        };

        let name = if py || !raw.starts_with('.') {
            let trimmed = raw.strip_prefix("node:").unwrap_or(raw);

            MODULE_NAME
                .find(trimmed)
                .and_then(|matched| trimmed.get(matched.range()))
                .unwrap_or(raw)
                .to_owned()
        } else {
            "(local)".to_owned()
        };

        if seen.insert(name.clone()) {
            names.push(name);
        }
    }

    names.truncate(8);
    names
}

/// The script a command feeds an interpreter (heredoc, `-c`/`-e`) and what it does; none when none runs.
pub fn script_profile(command: &str) -> Option<ScriptProfile> {
    let running = running_segment(command);
    let interp = words(&running)
        .find(|word| !assignment(word))
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned();

    if !is_match(&INTERPRETERS, &interp) {
        return None;
    }

    let heredoc = HEREDOC_BODY
        .find(command)
        .and_then(|found| group(&found, command, 2));
    let snippet = SNIPPET
        .find(command)
        .and_then(|found| group(&found, command, 2));

    let Some(body) = heredoc.or(snippet) else {
        return if is_match(&MODULE_FLAG, &running) || !is_match(&NAMED_FILE, &running) {
            None
        } else {
            Some(ScriptProfile {
                interp,
                bytes: 0,
                imports: Vec::new(),
                reads: 0,
                writes: 0,
                json: false,
            })
        };
    };

    let writes = WRITES.find_iter(body).count();
    let reads = READS.find_iter(body).count().saturating_sub(writes);
    let imports = imports_of(body, &interp);
    let json = imports.iter().any(|index| index == "json") || is_match(&JSON_USE, body);

    Some(ScriptProfile {
        interp,
        bytes: utf16_len(body),
        imports,
        reads,
        writes,
        json,
    })
}

/// Sizes are in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OutputSize {
    pub out: usize,
    pub err: usize,
    pub lines: usize,
}

fn line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.split('\n')
            .count()
            .saturating_sub(usize::from(text.ends_with('\n')))
    }
}

fn walk(node: &Value, depth: usize, total: &mut usize, nl: &mut usize) {
    match node {
        Value::String(text) => {
            *total = total.saturating_add(utf16_len(text));
            *nl = nl.saturating_add(line_count(text));
        }
        Value::Array(items) if depth < 3 => {
            for child in items {
                walk(child, depth.saturating_add(1), total, nl);
            }
        }
        Value::Object(map) if depth < 3 => {
            for (_, child) in map.iter().filter(|(key, _)| key.as_str() != "type") {
                walk(child, depth.saturating_add(1), total, nl);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {}
    }
}

pub fn output_size(response: Option<&Value>) -> Option<OutputSize> {
    match response? {
        Value::String(text) => Some(OutputSize {
            out: utf16_len(text),
            err: 0,
            lines: line_count(text),
        }),
        Value::Object(map) => {
            let field = |key: &str| map.get(key).and_then(Value::as_str);
            let (stdout, stderr) = (field("stdout"), field("stderr"));

            if stdout.is_some() || stderr.is_some() {
                return Some(OutputSize {
                    out: stdout.map_or(0, utf16_len),
                    err: stderr.map_or(0, utf16_len),
                    lines: line_count(stdout.unwrap_or("")),
                });
            }

            let (mut total, mut nl) = (0, 0);

            walk(response?, 0, &mut total, &mut nl);

            Some(OutputSize {
                out: total,
                err: 0,
                lines: nl,
            })
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) => None,
    }
}

/// A fixed class and exit code (`exit 1: not found`), never any of the message.
pub fn failure_class(error: &str, interrupted: bool) -> String {
    if interrupted {
        return "interrupted".to_owned();
    }

    let code = EXIT_CODE
        .find(error)
        .and_then(|found| group(&found, error, 1));
    let check = CHECK_KIND
        .find(error)
        .and_then(|found| group(&found, error, 1));

    // The queue gave up: nothing was judged, whatever the output above the message says.
    if code == Some("75") && check.is_none() && error.contains("overbridge check: ") {
        return "exit 75: check queue".to_owned();
    }

    let class = check.map_or_else(
        || {
            FAIL_CLASSES
                .iter()
                .find(|(regex, _)| is_match(regex, error))
                .map_or("other", |(_, ch)| ch)
                .to_owned()
        },
        |kind| format!("check {kind}"),
    );

    code.map_or_else(
        || format!("error: {class}"),
        |ch| format!("exit {ch}: {class}"),
    )
}

#[cfg(test)]
mod running_tests {
    use rstest::rstest;

    use super::running_segment;

    #[rstest]
    #[case::quoted_lines("PASS='a\npw\nb' && ./run", "PASS='a")]
    #[case::array_lines("x=(\n pw\n)\nls", "x=(")]
    fn first_line_only(#[case] cmd: &str, #[case] want: &str) {
        assert_eq!(running_segment(cmd), want);
    }
}
