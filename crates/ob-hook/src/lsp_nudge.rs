//! After-the-call advice for the language-server rules in `docs/lsp-system.md` section 4c: "symbol-grep" (a text search aimed at a
//! Rust or TypeScript symbol, from Bash, the REPL's dollar-template form or the Grep tool) and "whole-file-read" (a whole read of a long Rust or
//! TypeScript file, from Read or `cat`).
//!
//! Advice only, never a block. Off unless `OVERBRIDGE_LSP_NUDGE` is set (the root `lsp` config block replaces that switch once
//! `ob-config`'s root file has room for it); `OVERBRIDGE_NO_LSP_NUDGE` turns it off again. Pure over the call plus a small store
//! (`lsp_rules.rs`) of when each rule last fired, so the hook stays at its fast-path cost: no socket, no process. It points at
//! Claude Code's built-in `LSP` tool; the obd-owned service in the design would change only the sentence the advice says.

use std::path::Path;

use ob_shellview::split_command;
use serde_json::Value;

use crate::lsp_rules::{Hit, SYMBOL_GREP, Seen, Tuning, WHOLE_FILE_READ, step};
use crate::util::str_field;

/// The shortest name worth a language-server lookup; shorter ones are mostly ordinary words.
const MIN_SYMBOL_LEN: usize = 4;

/// Flags that make a search print file names, counts or nothing: no language-server call replaces them.
const LISTING_FLAGS: &[&str] = &[
    "--files",
    "--files-with-matches",
    "--files-without-match",
    "--count",
    "--count-matches",
    "--quiet",
];

/// Short flags that do the same, alone or inside a cluster such as `-rl`.
const LISTING_LETTERS: &str = "lLcq";

/// Flags that take the next word as their value, so the value is neither the pattern nor a path.
const VALUE_FLAGS: &[&str] = &[
    "-A",
    "-B",
    "-C",
    "-m",
    "-j",
    "-d",
    "-f",
    "-T",
    "--max-count",
    "--context",
    "--after-context",
    "--before-context",
    "--max-depth",
    "--threads",
    "--sort",
    "--sortr",
    "--type-not",
];

/// The flags that narrow a search by file kind or glob, whose value says what is searched.
const FILTER_FLAGS: &[&str] = &["-g", "--glob", "-t", "--type"];

/// The flags that carry the pattern as their value.
const PATTERN_FLAGS: &[&str] = &["-e", "--regexp"];

/// File types and extensions the language servers in the design cover.
const CODE_KINDS: &[&str] = &["rs", "rust", "ts", "tsx", "mts", "cts", "typescript"];

/// What a search looks for and where.
#[derive(Debug, PartialEq, Eq)]
struct Search {
    pattern: String,
    paths: Vec<String>,
    filters: Vec<String>,
}

fn program_args(argv: &[String]) -> Option<&[String]> {
    let (program, rest) = argv.split_first()?;
    let name = program.rsplit('/').next().unwrap_or(program);

    match (name, rest.split_first()) {
        ("rg" | "grep" | "egrep", _) => Some(rest),
        ("git", Some((subcommand, after))) if subcommand == "grep" => Some(after),
        _ => None,
    }
}

fn is_listing(flag: &str) -> bool {
    if LISTING_FLAGS.contains(&flag) {
        return true;
    }
    let cluster = flag.strip_prefix('-').filter(|rest| !rest.starts_with('-'));

    cluster.is_some_and(|letters| {
        letters.len() <= 4
            && letters.chars().all(|letter| letter.is_ascii_alphabetic())
            && letters
                .chars()
                .any(|letter| LISTING_LETTERS.contains(letter))
    })
}

/// The pattern, paths and file filters of one search command, or `None` for a listing search or a form not understood.
fn search_of(argv: &[String]) -> Option<Search> {
    let mut words = program_args(argv)?.iter();
    let mut positional: Vec<String> = Vec::new();
    let mut explicit: Option<String> = None;
    let mut filters: Vec<String> = Vec::new();
    let mut only_positional = false;

    while let Some(word) = words.next() {
        if only_positional || !word.starts_with('-') || word == "-" {
            positional.push(word.clone());
        } else if word == "--" {
            only_positional = true;
        } else if is_listing(word) {
            return None;
        } else if PATTERN_FLAGS.contains(&word.as_str()) {
            explicit = Some(words.next()?.clone());
        } else if FILTER_FLAGS.contains(&word.as_str()) {
            filters.push(words.next()?.clone());
        } else if VALUE_FLAGS.contains(&word.as_str()) {
            words.next()?;
        }
    }

    let mut rest = positional.into_iter();
    let pattern = explicit.or_else(|| rest.next())?;

    Some(Search {
        pattern,
        paths: rest.collect(),
        filters,
    })
}

/// Whether a path names Rust or TypeScript only. A path with no extension, or `.`, is a folder and counts.
fn is_code_path(value: &str) -> bool {
    let name = value.rsplit('/').next().unwrap_or(value);

    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => CODE_KINDS.contains(&extension),
        _ => true,
    }
}

/// Whether a file filter (a glob or a type name) names Rust or TypeScript only.
fn is_code_filter(value: &str) -> bool {
    let name = value.rsplit('/').next().unwrap_or(value);
    let trimmed = name.trim_matches(|letter: char| matches!(letter, '*' | '!' | '\'' | '"'));
    let kind = trimmed.rsplit('.').next().unwrap_or(trimmed);

    CODE_KINDS.contains(&kind)
}

/// The identifier a pattern is, when it is shaped like one: `snake_case`, `camelCase` or `PascalCase`, optionally path-qualified
/// (`Type::method`). Plain words, `SCREAMING_CASE` constants, and anything with regex or space characters are not symbols.
fn symbol_of(pattern: &str) -> Option<&str> {
    let bare = pattern.trim_start_matches("\\b").trim_end_matches("\\b");
    let last = bare.rsplit("::").next()?;
    let identifier = !last.is_empty()
        && last
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '_')
        && bare
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '_' || letter == ':');
    let starts_well = last
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    let has_lower = last.chars().any(|letter| letter.is_ascii_lowercase());
    let has_upper = last.chars().any(|letter| letter.is_ascii_uppercase());
    let qualified = bare.contains("::");
    let shaped = has_lower && (last.contains('_') || has_upper || qualified);

    (identifier && starts_well && last.len() >= MIN_SYMBOL_LEN && shaped).then_some(bare)
}

/// The symbol a command line searches for, with the language searched, when it is a code search worth advice.
fn symbol_searched(command: &str) -> Option<(String, &'static str)> {
    if command.contains('|') {
        return None;
    }

    let segments = split_command(command).ok()?;

    segments
        .iter()
        .find_map(|argv| symbol_in(&search_of(argv)?))
}

/// The symbol a search is for, when it is aimed at Rust or TypeScript only.
fn symbol_in(search: &Search) -> Option<(String, &'static str)> {
    let aimed_at_code = search.paths.iter().all(|path| is_code_path(path))
        && search.filters.iter().all(|filter| is_code_filter(filter));

    if !aimed_at_code {
        return None;
    }

    let symbol = symbol_of(&search.pattern)?.to_owned();
    let mut langs = search
        .paths
        .iter()
        .chain(&search.filters)
        .map(|value| lang_of(value))
        .filter(|lang| !lang.is_empty());
    let first = langs.next().unwrap_or("");

    Some((
        symbol,
        if langs.all(|lang| lang == first) {
            first
        } else {
            "mixed"
        },
    ))
}

/// The language a path, glob or file type names: `rust`, `typescript`, or empty when it names neither.
pub(crate) fn lang_of(value: &str) -> &'static str {
    let name = value.rsplit('/').next().unwrap_or(value);
    let trimmed = name.trim_matches(|letter: char| matches!(letter, '*' | '!' | '\'' | '"'));
    let kind = trimmed.rsplit('.').next().unwrap_or(trimmed);

    match kind {
        "rs" | "rust" => "rust",
        "ts" | "tsx" | "mts" | "cts" | "typescript" => "typescript",
        _ => "",
    }
}

/// Whether search output names a file a language server does not index (`path.ext:...` with another extension).
fn names_other_files(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let Some((path, _)) = line.split_once(':') else {
            return false;
        };
        let name = path.rsplit('/').next().unwrap_or(path);

        !path.contains(char::is_whitespace)
            && name.rsplit_once('.').is_some_and(|(stem, extension)| {
                !stem.is_empty() && !CODE_KINDS.contains(&extension)
            })
    })
}

/// The commands inside the dollar-prefixed backtick templates of a REPL script that have no interpolation.
fn template_commands(code: &str) -> Vec<&str> {
    code.split("$`")
        .skip(1)
        .filter_map(|rest| rest.split_once('`').map(|(command, _)| command))
        .filter(|command| !command.contains("${"))
        .collect()
}

fn symbol_hit(found: (String, &'static str), stdout: &str) -> Seen {
    Seen::Hit {
        stray: names_other_files(stdout),
        hit: Hit {
            rule: SYMBOL_GREP,
            key: found.0,
            lang: found.1,
        },
    }
}

/// A `cat` of one Rust or TypeScript file that printed at least `min_lines` lines.
fn cat_hit(command: &str, stdout: &str, min_lines: u64) -> Option<Seen> {
    let segments = split_command(command).ok()?;
    let [argv] = segments.as_slice() else {
        return None;
    };
    let [program, path] = argv.as_slice() else {
        return None;
    };
    let lang = lang_of(path);

    (program.rsplit('/').next() == Some("cat")
        && !path.starts_with('-')
        && !lang.is_empty()
        && u64::try_from(stdout.lines().count()).ok()? >= min_lines)
        .then(|| whole_read(path, lang))
}

fn whole_read(path: &str, lang: &'static str) -> Seen {
    Seen::Hit {
        stray: false,
        hit: Hit {
            rule: WHOLE_FILE_READ,
            key: path.to_owned(),
            lang,
        },
    }
}

fn bash_seen(input: &Value, tuning: Tuning) -> Seen {
    let command =
        str_field(input.get("tool_input").unwrap_or(&Value::Null), "command").unwrap_or("");
    let stdout = input
        .get("tool_response")
        .and_then(|response| str_field(response, "stdout"))
        .unwrap_or("");

    if command.is_empty() {
        return Seen::Other;
    }

    symbol_searched(command)
        .map(|found| symbol_hit(found, stdout))
        .or_else(|| cat_hit(command, stdout, tuning.whole_file_lines))
        .unwrap_or(Seen::Other)
}

fn repl_seen(input: &Value) -> Seen {
    let code = str_field(input.get("tool_input").unwrap_or(&Value::Null), "code").unwrap_or("");

    template_commands(code)
        .into_iter()
        .find_map(symbol_searched)
        .map_or(Seen::Other, |found| symbol_hit(found, ""))
}

/// The Grep tool in content mode: a listing (`files_with_matches`, `count`) is no symbol lookup.
fn grep_seen(input: &Value) -> Seen {
    let args = input.get("tool_input").unwrap_or(&Value::Null);
    let field = |key: &str| str_field(args, key).filter(|text| !text.is_empty());

    if field("output_mode") != Some("content") {
        return Seen::Other;
    }

    let Some(pattern) = field("pattern") else {
        return Seen::Other;
    };
    let search = Search {
        pattern: pattern.to_owned(),
        paths: field("path").map(str::to_owned).into_iter().collect(),
        filters: [field("glob"), field("type")]
            .into_iter()
            .flatten()
            .map(str::to_owned)
            .collect(),
    };

    symbol_in(&search).map_or(Seen::Other, |found| symbol_hit(found, ""))
}

/// How many lines a Read call returned or the file has: the tool's own count, else the lines of the text it returned.
fn lines_read(input: &Value) -> Option<u64> {
    let response = input.get("tool_response")?;
    let file = response.get("file").unwrap_or(response);

    file.get("totalLines")
        .or_else(|| file.get("numLines"))
        .and_then(Value::as_u64)
        .or_else(|| {
            let text = str_field(file, "content")?;

            u64::try_from(text.lines().count()).ok()
        })
}

/// The Read tool with no offset and no limit on a long Rust or TypeScript file.
fn read_seen(input: &Value, min_lines: u64) -> Seen {
    let args = input.get("tool_input").unwrap_or(&Value::Null);
    let ranged = ["offset", "limit"]
        .iter()
        .any(|key| args.get(key).is_some_and(|value| !value.is_null()));
    let path = str_field(args, "file_path").unwrap_or("");
    let lang = lang_of(path);

    if ranged || lang.is_empty() || lines_read(input).is_none_or(|lines| lines < min_lines) {
        return Seen::Other;
    }

    whole_read(path, lang)
}

/// What a finished call was, as far as the rules care.
fn seen_of(input: &Value, tuning: Tuning) -> Seen {
    match str_field(input, "tool_name") {
        Some("LSP") => Seen::Lsp,
        Some(name) if name.starts_with("mcp__overbridge__lsp_") => Seen::Lsp,
        Some("Bash") => bash_seen(input, tuning),
        Some("REPL") => repl_seen(input),
        Some("Grep") => grep_seen(input),
        Some("Read") => read_seen(input, tuning.whole_file_lines),
        _ => Seen::Other,
    }
}

fn message(hit: &Hit) -> String {
    let name = match hit.lang {
        "rust" => "Rust",
        "typescript" => "TypeScript",
        _ => "Rust or TypeScript",
    };

    if hit.rule == WHOLE_FILE_READ {
        return format!(
            "Advice only: `{}` is a long {name} file and was read whole. Outline first: the `LSP` tool with operation `documentSymbol` on it lists its types and functions with line ranges, then Read just the part you need with offset and limit. A whole read is right for a file you will rewrite.",
            hit.key
        );
    }

    let symbol = &hit.key;

    format!(
        "Advice only: `{symbol}` looks like a {name} symbol, and the search ran. For where it is defined, the `LSP` tool answers exactly: operation `workspaceSymbol` with query `{symbol}`, then `goToDefinition` or `findReferences` from the position it returns; `documentSymbol` lists a file's outline before you read it. Keep text search for strings, comments, tests and config, which a language server does not index."
    )
}

/// The advice for a finished call, at most once per window per rule; also records what the call says about the advice before it.
/// `state` is the per-workspace store and `log` the event log `overbridge history --by lsp` folds.
#[must_use]
pub(crate) fn lsp_advice(
    input: &Value,
    state: &Path,
    log: &Path,
    now: u64,
    tuning: Tuning,
) -> Option<String> {
    let seen = seen_of(input, tuning);

    step(state, log, &seen, now, tuning).map(|hit| message(&hit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    const CORPUS: &str = include_str!("../../../proto/fixtures/lsp-nudge/corpus.json");

    fn hit_of(seen: Seen) -> Value {
        match seen {
            Seen::Hit { hit, stray } => {
                json!({"rule": hit.rule, "key": hit.key, "lang": hit.lang, "stray": stray})
            }
            Seen::Lsp => json!("lsp"),
            Seen::Other => Value::Null,
        }
    }

    #[test]
    fn the_frozen_corpus_replays() {
        let corpus: Value = serde_json::from_str(CORPUS).unwrap();
        let cases = corpus.as_array().unwrap();

        assert!(cases.len() >= 30);

        for case in cases {
            assert_eq!(
                hit_of(seen_of(&case["input"], Tuning::default())),
                case["out"],
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn advises_once_per_window_and_logs_what_it_silenced() {
        let dir = tempfile::tempdir().unwrap();
        let (state, log) = (dir.path().join("ws.json"), dir.path().join("ws.jsonl"));
        let call =
            json!({"tool_name": "Bash", "tool_input": {"command": "rg -n read_advice_for crates"}});
        let tuning = Tuning::default();

        let first = lsp_advice(&call, &state, &log, 1_000, tuning);
        let second = lsp_advice(&call, &state, &log, 2_000, tuning);

        assert!(first.is_some_and(|text| text.contains("workspaceSymbol")));
        assert_eq!(second, None);
    }

    #[test]
    fn a_long_whole_read_gets_the_outline_advice() {
        let dir = tempfile::tempdir().unwrap();
        let (state, log) = (dir.path().join("ws.json"), dir.path().join("ws.jsonl"));
        let call = json!({
            "tool_name": "Read",
            "tool_input": {"file_path": "/w/src/big.rs"},
            "tool_response": {"type": "text", "file": {"totalLines": 900}}
        });

        let advice = lsp_advice(&call, &state, &log, 1, Tuning::default());

        assert!(
            advice.is_some_and(|text| text.contains("documentSymbol") && text.contains("big.rs"))
        );
    }
}
