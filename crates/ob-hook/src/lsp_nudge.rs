//! After-the-call advice for a shell text search aimed at a Rust or TypeScript symbol: `docs/lsp-system.md`, rule "symbol-grep".
//!
//! Advice only, never a block. Off unless `OVERBRIDGE_LSP_NUDGE` is set (the root `lsp` config block replaces that switch once
//! `ob-config`'s root file has room for it). Pure over the command text plus a small store of when it last fired, so the hook
//! stays at its fast-path cost: no socket, no process. It points at Claude Code's built-in `LSP` tool; the obd-owned service in
//! the design would change only the sentence the advice says.

use std::fs;
use std::path::Path;

use ob_shellview::split_command;
use serde_json::{Value, json};

/// How long one piece of advice silences the next, so a long search session is not nagged on every call.
const WINDOW_MS: u64 = 10 * 60_000;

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

/// The identifier a pattern is, when it is shaped like one: snake_case, camelCase or PascalCase, optionally path-qualified
/// (`Type::method`). Plain words, SCREAMING_CASE constants, and anything with regex or space characters are not symbols.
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
    let shaped =
        last.contains('_') && has_lower || has_lower && has_upper || qualified && has_lower;

    (identifier && starts_well && last.len() >= MIN_SYMBOL_LEN && shaped).then_some(bare)
}

/// The symbol a Bash command searches for, when it is a code search worth advice.
fn symbol_searched(command: &str) -> Option<String> {
    if command.contains('|') {
        return None;
    }

    let segments = split_command(command).ok()?;

    segments.iter().find_map(|argv| {
        let search = search_of(argv)?;
        let aimed_at_code = search.paths.iter().all(|path| is_code_path(path))
            && search.filters.iter().all(|filter| is_code_filter(filter));

        aimed_at_code.then(|| symbol_of(&search.pattern).map(str::to_owned))?
    })
}

fn message(symbol: &str) -> String {
    format!(
        "Advice only: `{symbol}` looks like a Rust or TypeScript symbol, and the search ran. For where it is defined, the `LSP` tool answers exactly: operation `workspaceSymbol` with query `{symbol}`, then `goToDefinition` or `findReferences` from the position it returns; `documentSymbol` lists a file's outline before you read it. Keep text search for strings, comments, tests and config, which a language server does not index."
    )
}

fn read_counts(file: &Path) -> (u64, u64, u64) {
    let stored: Value = fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let field = |key: &str| stored.get(key).and_then(Value::as_u64).unwrap_or(0);

    (field("last"), field("fires"), field("suppressed"))
}

/// The advice for a finished Bash `command`, at most once per window. `file` is the per-workspace store, which also counts how
/// often the rule matched and how often the window silenced it: the numbers `overbridge history` will show.
#[must_use]
pub(crate) fn lsp_advice_for(command: &str, file: &Path, now: u64) -> Option<String> {
    let symbol = symbol_searched(command)?;
    let (last, fires, suppressed) = read_counts(file);
    let silenced = last != 0 && now.saturating_sub(last) < WINDOW_MS;
    let record = if silenced {
        json!({"last": last, "fires": fires, "suppressed": suppressed.saturating_add(1)})
    } else {
        json!({"last": now, "fires": fires.saturating_add(1), "suppressed": suppressed})
    };

    if let Some(parent) = file.parent() {
        drop(fs::create_dir_all(parent));
    }
    drop(fs::write(file, record.to_string()));

    (!silenced).then(|| message(&symbol))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("rg -n read_advice_for crates/ob-hook", Some("read_advice_for"))]
    #[case("rg ClientError", Some("ClientError"))]
    #[case("rg -w handleSubmit src --glob '*.ts'", Some("handleSubmit"))]
    #[case("grep -rn UserService src/app.ts", Some("UserService"))]
    #[case("git grep -n Tracker::observe", Some("Tracker::observe"))]
    #[case("rg -e parse_logs crates/ob-config/src", Some("parse_logs"))]
    #[case("cd crates && rg -n frame_len .", Some("frame_len"))]
    #[case("rg -l read_advice_for", None)]
    #[case("rg -rl read_advice_for", None)]
    #[case("rg --files-with-matches read_advice_for", None)]
    #[case("rg -c read_advice_for", None)]
    #[case("rg TODO src", None)]
    #[case("rg MAX_BODY src", None)]
    #[case("rg frame src", None)]
    #[case("rg 'two words' src", None)]
    #[case("rg 'foo.*bar_baz' src", None)]
    #[case("rg read_advice_for README.md", None)]
    #[case("rg read_advice_for --glob '*.md'", None)]
    #[case("rg read_advice_for -t py", None)]
    #[case("rg -A 3 -g '*.rs' read_advice_for", Some("read_advice_for"))]
    #[case("cat crates/ob-hook/src/lib.rs", None)]
    #[case("ls | rg read_advice", None)]
    fn finds_the_symbol_a_code_search_is_for(
        #[case] command: &str,
        #[case] expected: Option<&str>,
    ) {
        assert_eq!(symbol_searched(command).as_deref(), expected);
    }

    #[test]
    fn advises_once_per_window_and_counts_what_it_silenced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lsp-nudge/ws.json");
        let command = "rg -n read_advice_for crates";

        let first = lsp_advice_for(command, &file, 1_000);
        let second = lsp_advice_for(command, &file, 2_000);
        let later = lsp_advice_for(command, &file, 1_000 + WINDOW_MS);

        assert!(first.is_some_and(|text| text.contains("workspaceSymbol")));
        assert_eq!(second, None);
        assert!(later.is_some());
        assert_eq!(
            read_counts(&file),
            (1_000 + WINDOW_MS, 2, 1),
            "last fire, fires, suppressed"
        );
    }

    #[test]
    fn a_command_that_is_no_symbol_search_leaves_no_store() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lsp-nudge/ws.json");

        assert_eq!(lsp_advice_for("rg TODO src", &file, 5), None);
        assert!(!file.exists());
    }
}
