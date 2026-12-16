//! A tool call's arguments: the argv they become, the schema text and the error messages naming a working call.
//! Mirrors `toArgv`, `describeParam`, `exampleText`, `failureText` and `softFailure` in `src/native-tools.ts`.

use crate::js;
use crate::json::{Json, insert_pair};
use crate::table::{Flag, FlagType, Positional, Scope, Spec, Table};

/// The prefix of Claude's name for a tool.
pub const MCP_PREFIX: &str = "mcp__overbridge__";

/// What an argument accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    String,
    Id,
    Number,
    Boolean,
    List,
}

impl Kind {
    /// The type as the schema description words it.
    pub const fn text(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Id => "number or string",
            Self::Number => "number or numeric string",
            Self::Boolean => "boolean",
            Self::List => "array of strings, or one comma-separated string",
        }
    }
}

/// A positional or a flag.
#[derive(Debug, Clone, Copy)]
pub enum Param<'a> {
    Positional(&'a Positional),
    Flag(&'a Flag),
}

impl<'a> Param<'a> {
    pub fn name(&self) -> &'a str {
        match self {
            Self::Positional(p) => &p.name,
            Self::Flag(f) => &f.name,
        }
    }

    pub fn description(&self) -> &'a str {
        match self {
            Self::Positional(p) => &p.description,
            Self::Flag(f) => &f.description,
        }
    }

    pub fn example(&self) -> Option<&'a Json> {
        match self {
            Self::Positional(p) => p.example.as_ref(),
            Self::Flag(f) => f.example.as_ref(),
        }
    }

    pub const fn kind(&self) -> Kind {
        match self {
            Self::Positional(p) if p.rest => Kind::List,
            Self::Positional(p) if p.numeric => Kind::Id,
            Self::Positional(_) => Kind::String,
            Self::Flag(f) => match f.kind {
                FlagType::String if f.numeric => Kind::Id,
                FlagType::String => Kind::String,
                FlagType::Number => Kind::Number,
                FlagType::Boolean => Kind::Boolean,
                FlagType::List => Kind::List,
            },
        }
    }
}

impl Spec {
    /// Positionals, then flags, in the order the tool lists them.
    pub fn params(&self) -> impl Iterator<Item = Param<'_>> {
        self.positionals
            .iter()
            .map(Param::Positional)
            .chain(self.flags.iter().map(Param::Flag))
    }

    /// Whether a caller of kind `scope`-matching `who` may use this tool.
    pub fn allowed_for(&self, who: crate::server::Who) -> bool {
        match self.scope {
            Scope::Any => true,
            Scope::Workspace => who == crate::server::Who::Workspace,
            Scope::Orchestrator => who == crate::server::Who::Orchestrator,
        }
    }
}

/// A working value for `p`: its own example, else one by name.
pub fn example_of(table: &Table, p: Param<'_>) -> Option<Json> {
    p.example()
        .or_else(|| table.examples.get(p.name()))
        .cloned()
        .or_else(|| (p.kind() == Kind::Boolean).then_some(Json::Bool(true)))
}

/// The arguments of a working call: every required one and every one with an example of its own.
pub fn example_args(table: &Table, spec: &Spec) -> Json {
    let mut out = Vec::new();

    for p in spec.params() {
        let required = matches!(p, Param::Positional(q) if q.required);

        if required || p.example().is_some() {
            let value =
                example_of(table, p).unwrap_or_else(|| Json::text(format!("<{}>", p.name())));
            insert_pair(&mut out, String::from(p.name()), value);
        }
    }

    Json::Obj(out)
}

/// A working call as Claude shows it: `mcp__overbridge__history {"by":"commands","hours":24}`.
pub fn example_text(table: &Table, spec: &Spec) -> String {
    format!(
        "{MCP_PREFIX}{} {}",
        spec.tool,
        example_args(table, spec).stringify()
    )
}

/// An argument's description with its exact type and an example.
pub fn describe_param(table: &Table, p: Param<'_>) -> String {
    let example =
        example_of(table, p).map_or_else(String::new, |e| format!(", e.g. {}", e.stringify()));

    format!("{} [{}{example}]", p.description(), p.kind().text())
}

/// A received value for an error message.
fn show(v: Option<&Json>) -> String {
    let text = v.map_or_else(|| String::from("undefined"), Json::stringify);
    let cut = if js::utf16_len(&text) > 60 {
        format!("{}...", js::utf16_prefix(&text, 57))
    } else {
        text
    };

    match v {
        Some(Json::Arr(_) | Json::Obj(_)) => cut,
        other => format!("{cut} ({})", other.map_or("undefined", Json::type_name)),
    }
}

/// One word from a string or a number; none for anything else and for a blank string. `keep` leaves a string as sent, else it is trimmed.
fn word_of(v: Option<&Json>, keep: bool) -> Option<String> {
    match v? {
        Json::Str(s) if js::trim(s).is_empty() => None,
        Json::Str(s) => Some(if keep {
            s.clone()
        } else {
            String::from(js::trim(s))
        }),
        Json::Num(n) if n.is_finite() => Some(js::number_to_string(*n)),
        _ => None,
    }
}

/// The words of a list argument: an array, or one string or number, split at commas and spaces. None when an item is no word.
fn words_of(v: &Json) -> Option<Vec<String>> {
    let single = std::slice::from_ref(v);
    let items = match v {
        Json::Arr(items) => items.as_slice(),
        _ => single,
    };
    let mut out = Vec::new();

    for item in items {
        match word_of(Some(item), false) {
            Some(w) => out.extend(
                w.split(|c: char| js::is_space(c) || c == ',')
                    .filter(|p| !p.is_empty())
                    .map(String::from),
            ),
            None if matches!(item, Json::Str(_)) => {}
            None => return None,
        }
    }

    Some(out)
}

const fn is_empty_value(v: Option<&Json>) -> bool {
    match v {
        None | Some(Json::Null) => true,
        Some(Json::Str(s)) => s.is_empty(),
        Some(Json::Arr(items)) => items.is_empty(),
        Some(_) => false,
    }
}

/// Builds the message for an argument of the wrong shape: its name, what it must be and what was received.
type Bad<'a> = &'a dyn Fn(&str, &str, Option<&Json>) -> String;

/// Add one flag to §argv§: nothing for an absent or false one, an error for one of the wrong shape.
fn push_flag(
    f: &Flag,
    v: Option<&Json>,
    argv: &mut Vec<String>,
    bad: Bad<'_>,
) -> Result<(), String> {
    if matches!(v, None | Some(Json::Null | Json::Bool(false)))
        || v.and_then(Json::as_str) == Some("")
    {
        return Ok(());
    }

    match f.kind {
        FlagType::Boolean => {
            if v.and_then(Json::as_str) == Some("false") {
                return Ok(());
            }

            if !(matches!(v, Some(Json::Bool(true))) || v.and_then(Json::as_str) == Some("true")) {
                return Err(bad(&f.name, "true or false", v));
            }

            argv.push(format!("--{}", f.name));
        }
        FlagType::List => {
            let Some(words) = v.and_then(words_of) else {
                return Err(bad(&f.name, Kind::List.text(), v));
            };

            if !words.is_empty() {
                argv.push(format!("--{}", f.name));
                argv.push(words.join(","));
            }
        }
        FlagType::Number => {
            let text = word_of(v, false)
                .map(|w| w.strip_prefix('#').map_or_else(|| w.clone(), String::from));
            // the CLI reads it with Number(), so ".5" and "1e2" stay accepted; a zero, negative or non-finite one is not a window
            let value = text.as_deref().map_or(f64::NAN, js::parse_number);

            let Some(text) = text.filter(|_| value > 0.0 && value.is_finite()) else {
                let example = f.example.clone().unwrap_or(Json::Num(24.0));
                let expected = format!(
                    "a positive number or numeric string, such as {}",
                    example.stringify()
                );

                return Err(bad(&f.name, &expected, v));
            };

            argv.push(format!("--{}", f.name));
            argv.push(text);
        }
        FlagType::String => {
            let Some(w) = word_of(v, !f.numeric) else {
                return Err(bad(&f.name, "a non-empty string", v));
            };

            argv.push(format!("--{}", f.name));
            argv.push(w);
        }
    }

    Ok(())
}

/// Add one positional to §tail§ (the words after the flags): an error for a missing required one or one of the wrong shape.
fn push_positional(
    p: &Positional,
    v: Option<&Json>,
    tail: &mut Vec<String>,
    bad: Bad<'_>,
    eg: &str,
) -> Result<(), String> {
    let missing = || format!("missing {} ({}).{eg}", p.name, p.description);

    if is_empty_value(v) {
        return if p.required { Err(missing()) } else { Ok(()) };
    }

    if p.rest {
        let Some(words) = v.and_then(words_of) else {
            let shape = if p.numeric {
                "numbers or strings"
            } else {
                "strings"
            };

            return Err(bad(
                &p.name,
                &format!("an array of {shape}, or one string"),
                v,
            ));
        };

        if p.required && words.is_empty() {
            return Err(missing());
        }

        tail.extend(words);

        return Ok(());
    }

    let Some(w) = word_of(v, p.text || !p.numeric) else {
        let expected = if p.numeric {
            "a number or non-empty string"
        } else {
            "a non-empty string"
        };

        return Err(bad(&p.name, expected, v));
    };

    if p.text {
        tail.push(String::from("--"));
        tail.push(w);
    } else if js::trim_start(&w).starts_with('-') {
        return Err(format!(
            "{} must not start with -, got {}.{eg}",
            p.name,
            Json::Str(w).stringify()
        ));
    } else {
        tail.push(w);
    }

    Ok(())
}

/// The CLI argv a tool call runs, from §given§ (an object); or a message naming the value, the shape and a working call.
pub fn to_argv(table: &Table, spec: &Spec, given: &Json) -> Result<Vec<String>, String> {
    let known: Vec<&str> = spec.params().map(|p| p.name()).collect();
    let eg = format!(" Example: {}", example_text(table, spec));
    let bad = |name: &str, expected: &str, v: Option<&Json>| {
        format!("{name} must be {expected}, got {}.{eg}", show(v))
    };

    if let Some(extra) = given
        .keys()
        .find(|k| !known.contains(k) && (*k != "json" || !spec.json))
    {
        let takes = if known.is_empty() {
            format!("{} takes no arguments", spec.tool)
        } else {
            format!("{} takes {}", spec.tool, known.join(", "))
        };

        return Err(format!("unknown argument '{extra}': {takes}.{eg}"));
    }

    let mut cmd = spec.cli.clone();
    let mut tail = Vec::new();

    for f in &spec.flags {
        push_flag(f, given.get(&f.name), &mut cmd, &bad)?;
    }

    for p in &spec.positionals {
        push_positional(p, given.get(&p.name), &mut tail, &bad, &eg)?;
    }

    if spec.json {
        cmd.push(String::from("--json"));
    }

    cmd.extend(tail);

    Ok(cmd)
}

/// Words that mark a failure as a usage mistake.
fn is_usage_mistake(text: &str) -> bool {
    let lower = text.to_lowercase();

    [
        "usage", "must be", "must not", "missing", "unknown", "invalid", "required", "needs a",
        "no repo", "expected",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

/// What a call that failed with `text` should tell the model: the message plus a hint and a working call when it was a usage mistake.
pub fn failure_text(table: &Table, spec: &Spec, text: &str) -> String {
    if js::trim_start(text).starts_with(['[', '{']) {
        return String::from(text);
    }

    let hint = table
        .hints
        .iter()
        .find(|h| h.tool == spec.tool && h.pattern.find(text).is_some())
        .map(|h| h.hint.as_str());
    let mut out = String::from(text);

    if let Some(h) = hint {
        out.push('\n');
        out.push_str(h);
    }

    if is_usage_mistake(text)
        && !hint.is_some_and(|h| h.contains("for example"))
        && !text.contains("Example:")
    {
        out.push_str("\n Example: ");
        out.push_str(&example_text(table, spec));
    }

    out
}

/// Calls that fail for a reason that is an answer: the text to return as a success.
pub fn soft_failure(spec: &Spec, text: &str) -> Option<String> {
    match spec.tool.as_str() {
        "config_get" if text.contains("is not set") => Some(format!(
            "{text} (an unset key is an answer, not a failure: treat it as absent; config_show lists every resolved key)"
        )),
        // a stopped merge is a result the JSON states, not a failed call
        "sync_main" if is_conflict_json(text) => Some(String::from(text)),
        "whoami" if text.contains("not inside a workspace") => Some(String::from(
            "none: this session is not inside a workspace (it is the orchestrator root). status with all=true lists every workspace.",
        )),
        _ => None,
    }
}

/// `/^\s*\{"status":\s*"conflict"/`.
fn is_conflict_json(text: &str) -> bool {
    js::trim_start(text)
        .strip_prefix("{\"status\":")
        .is_some_and(|rest| js::trim_start(rest).starts_with("\"conflict\""))
}
