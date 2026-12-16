//! Pure rules behind the focused diff's cross-block noise kinds (renames, threaded edits, modifiers, mirrors, docs).
//! They read the changed tokens difftastic reports (text plus grammar class), so no lexer or pattern guesses what
//! a word is. Each rule answers one question and never guesses: `None` or `false` means "show it".

use std::sync::LazyLock;

use regex::Regex;

use crate::js::trim;
use crate::lexer::is_word_char;
use crate::types::Token;

/// A name: word characters only, not starting with a digit.
pub fn is_ident(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
        && text.chars().all(is_word_char)
}

/// Words that carry meaning on their own: swapping one for another is never "just a rename".
const RESERVED: [&str; 10] = [
    "true",
    "false",
    "null",
    "undefined",
    "this",
    "self",
    "super",
    "None",
    "True",
    "False",
];

fn is_name_kind(kind: &str) -> bool {
    kind == "normal" || kind == "type"
}

/// The identifier pairs (old → new) by which a block's tokens differ, in order; `None` unless that is all that differs.
pub fn rename_pairs(removed: &[Token], added: &[Token]) -> Option<Vec<(String, String)>> {
    if removed.is_empty() || removed.len() != added.len() {
        return None;
    }
    let mut pairs: Vec<(String, String)> = Vec::new();

    for (from, to) in removed.iter().zip(added) {
        if !is_name_kind(&from.kind)
            || !is_name_kind(&to.kind)
            || !is_ident(&from.text)
            || !is_ident(&to.text)
            || RESERVED.contains(&from.text.as_str())
            || RESERVED.contains(&to.text.as_str())
            || from.text == to.text
        {
            return None;
        }

        match pairs.iter().find(|(file, _)| *file == from.text) {
            Some((_, existing)) if *existing != to.text => return None,
            Some(_) => {}
            None => pairs.push((from.text.clone(), to.text.clone())),
        }
    }

    Some(pairs)
}

/// Keywords that change only what the type checker or the module graph sees.
const MODIFIERS: [&str; 4] = ["export", "readonly", "declare", "override"];

/// True when the block only adds or only removes modifier keywords.
pub fn modifiers_only(removed: &[Token], added: &[Token]) -> bool {
    let run = if removed.is_empty() { added } else { removed };

    (removed.is_empty() || added.is_empty())
        && !run.is_empty()
        && run
            .iter()
            .all(|tail| tail.kind == "keyword" && MODIFIERS.contains(&tail.text.as_str()))
}

/// A pure insertion or deletion within lines that otherwise stay (a new argument at a call site): `+, target`.
/// The run must name or hold something, since a lone comma or bracket says nothing.
pub fn threaded_key(removed: &[Token], added: &[Token], paired: bool) -> Option<String> {
    if !paired || removed.is_empty() == added.is_empty() {
        return None;
    }
    let run = if removed.is_empty() { added } else { removed };

    if !run
        .iter()
        .any(|tail| matches!(tail.kind.as_str(), "normal" | "string" | "type"))
    {
        return None;
    }

    Some(format!(
        "{}{}",
        if added.is_empty() { "-" } else { "+" },
        run.iter()
            .map(|tail| tail.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    ))
}

/// Keys that describe any field, so a schema line carrying only these says nothing about which setting it is.
const GENERIC: [&str; 26] = [
    "description",
    "type",
    "default",
    "items",
    "properties",
    "required",
    "enum",
    "minimum",
    "maximum",
    "minlength",
    "maxlength",
    "pattern",
    "format",
    "title",
    "additionalproperties",
    "oneof",
    "anyof",
    "allof",
    "const",
    "examples",
    "string",
    "integer",
    "number",
    "boolean",
    "array",
    "object",
];

pub fn normalize_key(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|ch| is_word_char(*ch) && *ch != '_' && *ch != '$')
        .collect()
}

#[expect(
    clippy::expect_used,
    reason = "literal pattern covered by the rules tests"
)]
static JS_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[+-]?(?:[0-9]+\.?[0-9]*(?:[eE][+-]?[0-9]+)?|\.[0-9]+(?:[eE][+-]?[0-9]+)?|Infinity)|0[xX][0-9a-fA-F]+|0[oO][0-7]+|0[bB][01]+)$").expect("literal pattern compiles")
});

/// `!isNaN(Number(text))`: whether JavaScript reads the text as a number (the empty string reads as 0).
fn reads_as_number(text: &str) -> bool {
    let tail = trim(text);

    tail.is_empty() || JS_NUMBER.is_match(tail)
}

/// The setting names a schema or example block touches: its words, less generic schema words and prose. `None` when none is left.
pub fn mirror_keys(tokens: &[Token]) -> Option<Vec<String>> {
    let mut keys = Vec::new();

    for tail in tokens {
        if tail.kind == "delimiter" {
            continue;
        }
        let quoted = tail.text.chars().count() > 1 && tail.text.starts_with(['"', '\'']);
        let text = if quoted {
            crate::js::inner(&tail.text)
        } else {
            tail.text.clone()
        };

        if text.contains(' ')
            || GENERIC.contains(&text.to_lowercase().as_str())
            || reads_as_number(&text)
            || text.is_empty()
        {
            continue;
        }
        keys.push(normalize_key(&text));
    }

    if keys.is_empty() { None } else { Some(keys) }
}

fn base_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn ext_of(path: &str) -> String {
    path.rfind('.')
        .map_or(path, |idx| path.get(idx + 1..).unwrap_or(""))
        .to_lowercase()
}

/// A schema or example file: it restates settings the code defines.
pub fn is_mirror_file(path: &str) -> bool {
    let base = base_of(path).to_lowercase();

    [".schema.", ".example.", ".sample."]
        .iter()
        .any(|found| base.contains(found))
}

const DOCS_EXT: [&str; 5] = ["md", "mdx", "markdown", "rst", "adoc"];

const INSTRUCTION_FILES: [&str; 5] = [
    "claude.md",
    "agents.md",
    "skill.md",
    "gemini.md",
    "copilot-instructions.md",
];

const INSTRUCTION_DIRS: [&str; 9] = [
    "skills", ".claude", ".agents", ".cursor", "prompt", "prompts", "commands", "agents", "rules",
];

/// Files that tell an agent what to do are behaviour, not documentation, so they never count as docs.
pub fn is_docs_file(path: &str) -> bool {
    let base = base_of(path).to_lowercase();

    if !DOCS_EXT.contains(&ext_of(path).as_str())
        || INSTRUCTION_FILES.contains(&base.as_str())
        || base.ends_with(".instructions.md")
        || base.starts_with("claude.")
    {
        return false;
    }
    let dirs = path.rsplit_once('/').map_or("", |(dir, _)| dir);

    !dirs
        .split('/')
        .any(|dir| INSTRUCTION_DIRS.contains(&dir.to_lowercase().as_str()))
}
