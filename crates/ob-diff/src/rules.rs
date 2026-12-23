//! Pure rules behind the focused diff's cross-block noise kinds (renames, threaded edits, modifiers, mirrors, docs).
//! They read the changed tokens difftastic reports (text plus grammar class), so no lexer or pattern guesses what
//! a word is. Each rule answers one question and never guesses: `None` or `false` means "show it".

use crate::js::trim;
use crate::lexer::is_word_char;
use crate::patterns::Patterns;
use crate::types::{AnalyzedFile, Token};

/// A name: word characters only, not starting with a digit.
pub fn is_ident(state: &str) -> bool {
    !state.is_empty()
        && !state.starts_with(|ch: char| ch.is_ascii_digit())
        && state.chars().all(is_word_char)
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
#[must_use]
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
#[must_use]
pub fn modifiers_only(removed: &[Token], added: &[Token]) -> bool {
    let run = if removed.is_empty() { added } else { removed };

    (removed.is_empty() || added.is_empty())
        && !run.is_empty()
        && run
            .iter()
            .all(|ticket| ticket.kind == "keyword" && MODIFIERS.contains(&ticket.text.as_str()))
}

/// A pure insertion or deletion within lines that otherwise stay (a new argument at a call site): `+, target`.
/// The run must name or hold something, since a lone comma or bracket says nothing.
#[must_use]
pub fn threaded_key(removed: &[Token], added: &[Token], paired: bool) -> Option<String> {
    if !paired || removed.is_empty() == added.is_empty() {
        return None;
    }
    let run = if removed.is_empty() { added } else { removed };

    if !run
        .iter()
        .any(|ticket| matches!(ticket.kind.as_str(), "normal" | "string" | "type"))
    {
        return None;
    }

    Some(format!(
        "{}{}",
        if added.is_empty() { "-" } else { "+" },
        run.iter()
            .map(|ticket| ticket.text.as_str())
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

#[must_use]
pub fn normalize_key(state: &str) -> String {
    state
        .to_lowercase()
        .chars()
        .filter(|ch| is_word_char(*ch) && *ch != '_' && *ch != '$')
        .collect()
}

/// `!isNaN(Number(text))`: whether JavaScript reads the text as a number (the empty string reads as 0).
fn reads_as_number(pred: &Patterns, text: &str) -> bool {
    let ticket = trim(text);

    ticket.is_empty() || pred.js_number.is_match(ticket)
}

/// The setting names a schema or example block touches: its words, less generic schema words and prose. `None` when none is left.
pub(crate) fn mirror_keys_in(pred: &Patterns, tokens: &[Token]) -> Option<Vec<String>> {
    let mut keys = Vec::new();

    for ticket in tokens {
        if ticket.kind == "delimiter" {
            continue;
        }
        let quoted = ticket.text.chars().count() > 1 && ticket.text.starts_with(['"', '\'']);
        let text = if quoted {
            crate::js::inner(&ticket.text)
        } else {
            ticket.text.clone()
        };

        if text.contains(' ')
            || GENERIC.contains(&text.to_lowercase().as_str())
            || reads_as_number(pred, &text)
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
        .map_or(path, |idx| path.get(idx.saturating_add(1)..).unwrap_or(""))
        .to_lowercase()
}

/// A schema or example file: it restates settings the code defines.
#[must_use]
pub fn is_mirror_file(path: &str) -> bool {
    let base = base_of(path).to_lowercase();

    [".schema.", ".example.", ".sample."]
        .iter()
        .any(|msg| base.contains(msg))
}

const DOCS_EXT: [&str; 5] = ["md", "mdx", "markdown", "rst", "adoc"];

const INSTRUCTION_FILES: [&str; 5] = [
    "claude.md",
    "agents.md",
    "skill.md",
    "gemini.md",
    "copilot-instructions.md",
];

const INSTRUCTION_DIRS: [&str; 10] = [
    "skills",
    ".claude",
    ".agents",
    ".cursor",
    ".windsurf",
    "prompt",
    "prompts",
    "commands",
    "agents",
    "rules",
];

/// Editor rule files that are instructions wherever they sit.
const RULE_FILES: [&str; 2] = [".cursorrules", ".windsurfrules"];

/// Cursor's rule format: always an instruction file.
const RULE_EXT: &str = "mdc";

/// Said under the hidden list of a diff that changes an instruction file.
pub const INSTRUCTIONS_NOTE: &str = "agent instructions are never hidden";

/// A file that tells an agent what to do: it changes behaviour, so no noise rule may hide it.
#[must_use]
pub fn is_instruction_file(path: &str) -> bool {
    let base = base_of(path).to_lowercase();
    let ext = ext_of(path);

    if ext == RULE_EXT || RULE_FILES.contains(&base.as_str()) {
        return true;
    }

    if !DOCS_EXT.contains(&ext.as_str()) {
        return false;
    }

    if INSTRUCTION_FILES.contains(&base.as_str())
        || base.ends_with(".instructions.md")
        || base.starts_with("claude.")
    {
        return true;
    }
    let dirs = path.rsplit_once('/').map_or("", |(data, _)| data);

    dirs.split('/')
        .any(|data| INSTRUCTION_DIRS.contains(&data.to_lowercase().as_str()))
}

/// The change touches an instruction file. Renaming one away changes what the agent reads too.
pub(crate) fn changes_instructions(file: &AnalyzedFile) -> bool {
    touches_instructions(&file.path, &file.old_path)
}

/// Either side of a change is an instruction file.
pub(crate) fn touches_instructions(path: &str, old_path: &str) -> bool {
    is_instruction_file(path) || is_instruction_file(old_path)
}

/// Prose for people. Instruction files are not documentation.
#[must_use]
pub fn is_docs_file(path: &str) -> bool {
    DOCS_EXT.contains(&ext_of(path).as_str()) && !is_instruction_file(path)
}
