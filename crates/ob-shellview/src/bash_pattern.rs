//! What a Bash call is, for history, without its text: a normalised pattern, a profile of an interpreter script, the size of what a
//! tool returned and a class for why one failed. Port of `src/bash-pattern.ts` (without `enrichCall`, the hook's record glue).

use std::collections::HashSet;
use std::sync::LazyLock;

use regress::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::js::{
    self, group, is_match, is_ws, re, replace_with, sub, trim, utf16_len, utf16_prefix, words,
};
use crate::shell_view::shell_view;

/// The longest pattern kept.
pub const MAX_PATTERN: usize = 200;

/// Programs whose next word is a subcommand or task, kept in the pattern: `git status`, `nx run`, `bun test`.
const SUBCOMMANDS: [&str; 23] = [
    "git",
    "gh",
    "cargo",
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
    "nx",
    "bun",
    "bunx",
    "npm",
    "pnpm",
    "yarn",
    "turbo",
    "mise",
];

/// Programs whose second subcommand word is a verb worth keeping: `gh pr view`, `overbridge review plan`.
fn second_level(program: &str) -> &'static [&'static str] {
    match program {
        "gh" => &[
            "pr", "issue", "run", "repo", "release", "workflow", "stack", "project", "label",
            "auth", "cache",
        ],
        "docker" => &["compose", "container", "image", "volume", "network"],
        "kubectl" => &["config", "rollout"],
        "overbridge" => &[
            "review", "ci", "ship", "config", "repo", "server", "stats", "watch", "silence",
            "mods", "prs",
        ],
        _ => &[],
    }
}

/// Programs that run the command after them.
const RUNNERS: [&str; 9] = [
    "bunx", "npx", "pnpx", "xargs", "timeout", "env", "time", "nice", "sudo",
];

/// Words that open a clause of a compound command; the command after them is the one that runs.
const LEAD: [&str; 9] = [
    "do", "then", "else", "elif", "if", "while", "until", "!", "{",
];

/// Shell keywords: kept as they are, since they say what the command is.
const KEYWORDS: [&str; 16] = [
    "for", "while", "until", "do", "done", "if", "then", "else", "elif", "fi", "in", "case",
    "esac", "!", "{", "}",
];

/// The only words kept after a `program:` prefix (an Nx or just target).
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
    .map(|(p, c)| (re(p, "i"), c))
    .collect()
});

/// Split a command into words and operators (`&&`, `||`, `;`, `|`, newline), keeping quoted text inside its word.
pub fn tokenize(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut i = 0;

    let flush = |word: &mut String, out: &mut Vec<String>| {
        if !word.is_empty() {
            out.push(std::mem::take(word));
        }
    };

    while let Some(&c) = chars.get(i) {
        let prev = i.checked_sub(1).and_then(|p| chars.get(p)).copied();

        if let Some(q) = quote {
            word.push(c);

            if c == '\\' && q == '"' {
                i += 1;
                word.extend(chars.get(i));
            } else if c == q {
                quote = None;
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
            word.push(c);
        } else if c == '\\' {
            word.push(c);
            i += 1;
            word.extend(chars.get(i));
        } else if is_ws(c) && c != '\n' {
            flush(&mut word, &mut out);
        } else if c == '\n' || c == ';' {
            flush(&mut word, &mut out);
            out.push(";".to_owned());
        } else if (c == '&' || c == '|') && prev != Some('>') && prev != Some('<') {
            flush(&mut word, &mut out);

            if chars.get(i + 1) == Some(&c) {
                out.push(format!("{c}{c}"));
                i += 1;
            } else {
                out.push(if c == '|' { "|" } else { ";" }.to_owned());
            }
        } else {
            word.push(c);
        }

        i += 1;
    }

    flush(&mut word, &mut out);

    out
}

fn is_operator(t: &str) -> bool {
    matches!(t, "&&" | "||" | ";" | "|")
}

fn assignment(w: &str) -> bool {
    is_match(&ASSIGNMENT, w)
}

/// One word of a command as the pattern keeps it: a flag by name, a placeholder for anything that is data.
pub fn collapse_word(w: &str) -> String {
    if is_match(&REDIRECT, w) {
        return ">".to_owned();
    }

    if is_match(&LONG_FLAG, w) {
        return replace_with(&EQ_REST, w, false, |_| String::new());
    }

    // a short flag may carry its value glued on (`-pSECRET`): keep the flag letter or a short cluster, drop the rest
    if is_match(&SHORT_FLAG, w) {
        return if is_match(&SHORT_CLUSTER, w) {
            w.to_owned()
        } else {
            sub(w, 0, 2).to_owned()
        };
    }

    if assignment(w) {
        return "VAR=".to_owned();
    }

    if w.starts_with('$') {
        return "$".to_owned();
    }

    if w.starts_with(['"', '\'']) {
        return "S".to_owned();
    }

    if is_match(&URL, w) {
        return "URL".to_owned();
    }

    if is_match(&NUMBER, w) {
        return "N".to_owned();
    }

    if is_match(&HEX, w) && is_match(&DIGIT, w) && is_match(&HEX_LETTER, w) {
        return "H".to_owned();
    }

    if let Some(m) = TARGET.find(w) {
        return match group(&m, w, 1) {
            Some(t) if TARGETS.contains(&t) => format!("A:{t}"),
            _ => "A".to_owned(),
        };
    }

    // a jq filter or a dotfile has a leading dot and no folder
    if is_match(&DOTFILE, w) {
        return "A".to_owned();
    }

    let ext = EXTENSION.find(w).and_then(|m| group(&m, w, 1));

    if w.contains('/') || ext.is_some() {
        return ext.map_or_else(|| "P".to_owned(), |e| format!("P.{e}"));
    }

    "A".to_owned()
}

/// Collapse runs of the same placeholder: `P P P` is `P+`.
fn squeeze(words: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut count = 0;

    for w in words {
        let repeats = is_match(&PLACEHOLDER, w)
            && out
                .last()
                .is_some_and(|l| l.strip_suffix('+').unwrap_or(l) == w);

        if repeats {
            if let (0, Some(last)) = (count, out.last_mut()) {
                last.push('+');
            }

            count += 1;
        } else {
            out.push(w.clone());
            count = 0;
        }
    }

    out
}

/// The pattern of a Bash command and how many commands it chains and pipes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PatternResult {
    pub pattern: String,
    pub segs: usize,
    pub pipes: usize,
}

fn collapsed(words: &[String]) -> Vec<String> {
    squeeze(&words.iter().map(|w| collapse_word(w)).collect::<Vec<_>>())
}

/// The pattern of one simple command's words. `overbridge check|shell <repo> -- cmd` carries the pattern of `cmd`.
fn segment_pattern(words: &[String], depth: usize) -> String {
    let all_assignments = words.iter().all(|w| assignment(w));
    let mut list: Vec<String> = words
        .iter()
        .filter(|w| !assignment(w) || all_assignments)
        .cloned()
        .collect();
    let mut lead: Vec<String> = Vec::new();

    while list.len() > 1 && list.first().is_some_and(|w| LEAD.contains(&w.as_str())) {
        lead.push(list.remove(0));
    }

    if !lead.is_empty() {
        lead.push(segment_pattern(&list, depth));

        return lead.join(" ");
    }

    let first = list.first().map_or("", String::as_str);

    if KEYWORDS.contains(&first) {
        let mapped: Vec<String> = list
            .iter()
            .enumerate()
            .map(|(i, w)| {
                if i == 0 || KEYWORDS.contains(&w.as_str()) {
                    w.clone()
                } else {
                    collapse_word(w)
                }
            })
            .collect();

        return squeeze(&mapped).join(" ");
    }

    let program = unquote_ends(first)
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned();

    if !is_match(&PROGRAM, &program) {
        return collapsed(&list).join(" ");
    }

    let mut rest: Vec<String> = list.iter().skip(1).cloned().collect();
    let mut out = vec![program.clone()];

    if is_match(&SHELLS, &program) && depth < 2 {
        let body = rest
            .iter()
            .position(|w| is_match(&DASH_C, w))
            .and_then(|c| rest.get(c + 1));

        if let Some(body) = body.filter(|b| is_match(&QUOTE_WRAPPED, b)) {
            let inner = sub(body, 1, body.len().saturating_sub(1));

            return format!("{program} -c [{}]", pattern_of(inner, depth + 1).pattern);
        }
    }

    if RUNNERS.contains(&program.as_str()) && depth < 2 {
        let at = rest
            .iter()
            .position(|w| !w.starts_with('-') && !is_match(&DURATION, w));

        if let Some(at) = at {
            let head = collapsed(rest.get(..at).unwrap_or_default());
            let mut start = vec![program];

            start.extend(head);

            return format!(
                "{} {}",
                start.join(" "),
                segment_pattern(rest.get(at..).unwrap_or_default(), depth + 1)
            );
        }
    }

    let sub_word = rest.first().cloned();

    if let Some(sw) = sub_word
        .as_deref()
        .filter(|s| SUBCOMMANDS.contains(&program.as_str()) && is_match(&SUBWORD, s))
    {
        out.push(sw.to_owned());
        rest.remove(0);

        if second_level(&program).contains(&sw)
            && rest.first().is_some_and(|w| is_match(&SUBWORD, w))
        {
            out.push(rest.remove(0));
        }
    }

    let dash = if program == "overbridge" && matches!(sub_word.as_deref(), Some("check" | "shell"))
    {
        rest.iter().position(|w| w == "--")
    } else {
        None
    };

    if let Some(dash) = dash.filter(|_| depth < 2) {
        let mut parts = out;

        parts.extend(collapsed(rest.get(..dash).unwrap_or_default()));
        parts.push("--".to_owned());
        parts.push(segment_pattern(
            rest.get(dash + 1..).unwrap_or_default(),
            depth + 1,
        ));

        return parts.join(" ");
    }

    out.extend(rest.iter().map(|w| collapse_word(w)));

    squeeze(&out).join(" ")
}

fn unquote_ends(w: &str) -> &str {
    let w = w.strip_prefix(['\'', '"']).unwrap_or(w);

    w.strip_suffix(['\'', '"']).unwrap_or(w)
}

fn pattern_of(text: &str, depth: usize) -> PatternResult {
    let mut parts: Vec<String> = Vec::new();
    let mut segment: Vec<String> = Vec::new();
    let mut segs = 0;
    let mut pipes = 0;

    let close = |segment: &mut Vec<String>, parts: &mut Vec<String>, segs: &mut usize| {
        if let Some(first) = segment.first() {
            parts.push(segment_pattern(segment, depth));

            if !KEYWORDS.contains(&first.as_str()) {
                *segs += 1;
            }
        }

        segment.clear();
    };

    for t in tokenize(&shell_view(text)) {
        if is_operator(&t) {
            close(&mut segment, &mut parts, &mut segs);

            // a blank line or a leading operator joins nothing
            if parts.last().is_none_or(|p| is_operator(p)) {
                continue;
            }

            if t == "|" {
                pipes += 1;
            }

            parts.push(t);
        } else {
            segment.push(t);
        }
    }

    close(&mut segment, &mut parts, &mut segs);

    while parts.last().is_some_and(|p| is_operator(p)) {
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

/// The normalised pattern of a Bash command, and how many commands it chains and pipes. Empty pattern when nothing readable.
pub fn bash_pattern(command: &str) -> PatternResult {
    pattern_of(command, 0)
}

/// What a script an interpreter runs does with files and modules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScriptProfile {
    pub interp: String,
    /// Script size in UTF-16 code units (the TS field's name is `bytes`); 0 when it is a file the command only names.
    pub bytes: usize,
    pub imports: Vec<String>,
    pub reads: usize,
    pub writes: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub json: bool,
}

/// The command that actually runs: the first segment that is not a setup word, or the first command of a loop body.
pub fn running_segment(command: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    let mut last = 0;

    for m in SEGMENT_SPLIT.find_iter(command) {
        segments.push(trim(sub(command, last, m.start())));
        last = m.end();
    }

    segments.push(trim(js::from(command, last)));
    segments.retain(|s| !s.is_empty());

    let head = |s: &str| words(s).next().unwrap_or("").to_owned();
    let active: Vec<&str> = segments
        .iter()
        .copied()
        .filter(|s| !SETUP_WORDS.contains(&head(s).as_str()))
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
        .position(|(i, s)| i > 0 && is_match(&DO_WORD, s));

    match at.and_then(|a| active.get(a).map(|s| (a, *s))) {
        None => first.to_owned(),
        Some((a, s)) => {
            let body = replace_with(&DO_STRIP, s, false, |_| String::new());

            if body.is_empty() {
                active
                    .get(a + 1)
                    .map_or_else(|| first.to_owned(), |n| (*n).to_owned())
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

    for m in finder.find_iter(body) {
        let Some(raw) = group(&m, body, 1) else {
            continue;
        };

        let name = if py || !raw.starts_with('.') {
            let trimmed = raw.strip_prefix("node:").unwrap_or(raw);

            MODULE_NAME
                .find(trimmed)
                .and_then(|n| trimmed.get(n.range()))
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

/// The script a command feeds an interpreter (heredoc, `-c`/`-e` snippet) and what it does, or `None` when none runs.
pub fn script_profile(command: &str) -> Option<ScriptProfile> {
    let running = running_segment(command);
    let interp = words(&running)
        .find(|w| !assignment(w))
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
        .and_then(|m| group(&m, command, 2));
    let snippet = SNIPPET.find(command).and_then(|m| group(&m, command, 2));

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
    let json = imports.iter().any(|i| i == "json") || is_match(&JSON_USE, body);

    Some(ScriptProfile {
        interp,
        bytes: utf16_len(body),
        imports,
        reads,
        writes,
        json,
    })
}

/// What a tool returned, in characters: stdout, stderr, and the lines of stdout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OutputSize {
    pub out: usize,
    pub err: usize,
    pub lines: usize,
}

fn line_count(s: &str) -> usize {
    if s.is_empty() {
        0
    } else {
        s.split('\n').count() - usize::from(s.ends_with('\n'))
    }
}

fn walk(v: &Value, depth: usize, total: &mut usize, nl: &mut usize) {
    match v {
        Value::String(s) => {
            *total += utf16_len(s);
            *nl += line_count(s);
        }
        Value::Array(items) if depth < 3 => {
            for x in items {
                walk(x, depth + 1, total, nl);
            }
        }
        Value::Object(map) if depth < 3 => {
            for (_, x) in map.iter().filter(|(k, _)| k.as_str() != "type") {
                walk(x, depth + 1, total, nl);
            }
        }
        _ => {}
    }
}

/// The size of a tool response, or `None` when there is none to measure.
pub fn output_size(response: Option<&Value>) -> Option<OutputSize> {
    match response? {
        Value::String(s) => Some(OutputSize {
            out: utf16_len(s),
            err: 0,
            lines: line_count(s),
        }),
        Value::Object(map) => {
            let field = |k: &str| map.get(k).and_then(Value::as_str);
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
        _ => None,
    }
}

/// Why a tool call failed, as a fixed class and its exit code: `exit 1: not found`. Never any of the message.
pub fn failure_class(error: &str, interrupted: bool) -> String {
    if interrupted {
        return "interrupted".to_owned();
    }

    let code = EXIT_CODE.find(error).and_then(|m| group(&m, error, 1));
    let check = CHECK_KIND.find(error).and_then(|m| group(&m, error, 1));

    let class = match check {
        Some(kind) => format!("check {kind}"),
        None => FAIL_CLASSES
            .iter()
            .find(|(r, _)| is_match(r, error))
            .map_or("other", |(_, c)| c)
            .to_owned(),
    };

    match code {
        Some(c) => format!("exit {c}: {class}"),
        None => format!("error: {class}"),
    }
}
